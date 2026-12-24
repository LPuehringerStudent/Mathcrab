//! `READFILE`, `WRITEFILE` and the functions for binary, WAV and image files.

use mathcrab_io::{
    BinaryReadOptions, BinaryType, CellValue, Columns, ExcelSheet, GrayImage, IoError, IoPolicy,
    Matrix, RgbImage, Span, TableOptions,
};

use crate::error::ValueError;
use crate::eval::{io_matrix_to_value, value_to_io_matrix};
use crate::stdlib::image::{ColorSpace, Image, from_rgb, to_rgb};
use crate::stdlib::util::{
    nonnegative_integer, one_arg, real_f64, real_integer, string_ref, two_args, wrong_arity,
};
use crate::value::Value;

/// Runs the file function `name`, or returns `None` when it isn't one.
pub(crate) fn dispatch(
    policy: &IoPolicy,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    let result = match name {
        "readfile" => read_file(policy, args),
        "writefile" => write_file(policy, args),
        "readbin" => read_bin(policy, args),
        "writebin" => write_bin(policy, args),
        "getwavinfo" => wav_info(policy, args),
        "readwav" => read_wav(policy, args),
        "writewav" => write_wav(policy, args),
        "read_image" | "readimage" => read_gray("READ_IMAGE", policy, args),
        "readbmp" => read_gray("READBMP", policy, args),
        "writebmp" => write_gray(policy, args),
        _ => return color_image(policy, name, args),
    };
    Some(result)
}

/// `READRGB`, `WRITERGB` and their relatives for other colour systems.
fn color_image(policy: &IoPolicy, name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    use ColorSpace::{Hls, Hsv};
    // The colour system, and one channel if only that is wanted.
    let (space, channel) = match name {
        "readrgb" => (None, None),
        "read_red" => (None, Some(0)),
        "read_green" => (None, Some(1)),
        "read_blue" => (None, Some(2)),
        "read_hls" => (Some(Hls), None),
        "read_hue" => (Some(Hls), Some(0)),
        "read_light" => (Some(Hls), Some(1)),
        "read_hls_sat" => (Some(Hls), Some(2)),
        "read_hsv" => (Some(Hsv), None),
        "read_hsv_sat" => (Some(Hsv), Some(1)),
        "read_value" => (Some(Hsv), Some(2)),
        "writergb" => return Some(write_color("WRITERGB", policy, args, None)),
        "write_hls" => return Some(write_color("WRITE_HLS", policy, args, Some(Hls))),
        "write_hsv" => return Some(write_color("WRITE_HSV", policy, args, Some(Hsv))),
        _ => return None,
    };
    let name = name.to_ascii_uppercase();
    Some(read_color(&name, policy, args, space, channel))
}

fn read_gray(name: &str, policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let path = string_ref(one_arg(name, args)?)?;
    let image = mathcrab_io::read_image(policy, path).map_err(failed(name))?;
    let pixels = image.pixels.iter().map(|&pixel| f64::from(pixel));
    Image::from_pixels(
        image.height as usize,
        image.width as usize,
        pixels.collect(),
    )
    .matrix()
}

/// The pixels of a grayscale image as bytes.
fn bytes(image: &Image) -> Result<Vec<u8>, ValueError> {
    let byte = |&pixel: &f64| {
        if (0.0..=255.0).contains(&pixel) {
            Ok(pixel.round() as u8)
        } else {
            Err(invalid("the values must be from 0 to 255"))
        }
    };
    image.pixels().iter().map(byte).collect()
}

fn pixel_count(count: usize) -> Result<u32, ValueError> {
    u32::try_from(count).map_err(|_| invalid("the image is too large"))
}

fn write_gray(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    const NAME: &str = "WRITEBMP";
    let (path, value) = two_args(NAME, args)?;
    let (path, image) = (string_ref(path)?, Image::new(value)?);
    let (rows, cols) = image.size();
    let image = GrayImage::new(pixel_count(cols)?, pixel_count(rows)?, bytes(&image)?)
        .map_err(failed(NAME))?;
    mathcrab_io::write_gray(policy, path, &image).map_err(failed(NAME))?;
    Ok(value.clone())
}

fn read_color(
    name: &str,
    policy: &IoPolicy,
    args: &[Value],
    space: Option<ColorSpace>,
    channel: Option<usize>,
) -> Result<Value, ValueError> {
    let path = string_ref(one_arg(name, args)?)?;
    let image = mathcrab_io::read_rgb(policy, path).map_err(failed(name))?;
    let (rows, cols) = (image.height as usize, image.width as usize);
    let channels = channel.map_or(0..3, |channel| channel..channel + 1);
    let width = cols * channels.len();
    let mut pixels = vec![0.0; rows * width];
    for (index, color) in image.pixels.as_chunks::<3>().0.iter().enumerate() {
        let mut color = color.map(f64::from);
        if let Some(space) = space {
            color = from_rgb(space, color);
        }
        let (row, col) = (index / cols, index % cols);
        for (place, channel) in channels.clone().enumerate() {
            pixels[row * width + place * cols + col] = color[channel];
        }
    }
    Image::from_pixels(rows, width, pixels).matrix()
}

fn write_color(
    name: &str,
    policy: &IoPolicy,
    args: &[Value],
    space: Option<ColorSpace>,
) -> Result<Value, ValueError> {
    let (path, value) = two_args(name, args)?;
    let (path, image) = (string_ref(path)?, Image::new(value)?);
    let (rows, width) = image.size();
    if !width.is_multiple_of(3) {
        return Err(invalid(
            "a colour image has three matrices side by side, so its number of columns is a multiple of 3",
        ));
    }
    let cols = width / 3;
    let pixels = image.pixels();
    let mut colors = Vec::with_capacity(pixels.len());
    for row in pixels.chunks_exact(width) {
        for col in 0..cols {
            let color = [row[col], row[cols + col], row[2 * cols + col]];
            colors.extend(space.map_or(color, |space| to_rgb(space, color)));
        }
    }
    let samples = bytes(&Image::from_pixels(rows, width, colors))?;
    let image =
        RgbImage::new(pixel_count(cols)?, pixel_count(rows)?, samples).map_err(failed(name))?;
    mathcrab_io::write_rgb(policy, path, &image).map_err(failed(name))?;
    Ok(value.clone())
}

fn failed(name: &str) -> impl Fn(IoError) -> ValueError {
    move |error| ValueError::InvalidArgument(format!("{name} failed: {error}"))
}

fn invalid(message: &str) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// A whole number that is at least 1.
fn count(value: &Value) -> Result<usize, ValueError> {
    let count = usize::try_from(nonnegative_integer(value)?).ok();
    count
        .filter(|&count| count > 0)
        .ok_or_else(|| invalid("must be a positive integer"))
}

/// The first row or column, or the first and the last one, counted from 1.
fn span(value: Option<&Value>) -> Result<Span, ValueError> {
    let (first, last) = match value {
        None => return Ok(Span::default()),
        Some(Value::Vector(items)) => match items.as_slice() {
            [first, last] => (count(first)?, Some(count(last)?)),
            _ => return Err(invalid("must be a number or a vector of two numbers")),
        },
        Some(value) => (count(value)?, None),
    };
    if last.is_some_and(|last| last < first) {
        return Err(invalid("the last one must not lie before the first one"));
    }
    Ok(Span {
        first: first - 1,
        last: last.map(|last| last - 1),
    })
}

/// The width of each column from the positions where the columns end.
fn widths(ends: &Value) -> Result<Vec<usize>, ValueError> {
    let ends = match ends {
        Value::Vector(items) => items.as_slice(),
        value => std::slice::from_ref(value),
    };
    let mut previous = 0;
    let mut widths = Vec::with_capacity(ends.len());
    for end in ends {
        let end = count(end)?;
        if end <= previous {
            return Err(invalid("the ends of the columns must increase"));
        }
        widths.push(end - previous);
        previous = end;
    }
    Ok(widths)
}

fn is_workbook(path: &str) -> bool {
    let extension = path.rsplit_once('.').map(|(_, extension)| extension);
    extension.is_some_and(|extension| {
        ["xlsx", "xlsm"]
            .iter()
            .any(|workbook| extension.eq_ignore_ascii_case(workbook))
    })
}

fn read_file(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    const NAME: &str = "READFILE";
    let (path, kind, rest) = match args {
        [path, kind, rest @ ..] => (string_ref(path)?, string_ref(kind)?, rest),
        [path] => {
            let path = string_ref(path)?;
            let kind = if is_workbook(path) {
                "excel"
            } else {
                "delimited"
            };
            (path, kind, &[][..])
        }
        [] => return Err(wrong_arity(NAME, "1 to 7", 0)),
    };
    let kind = kind.to_ascii_lowercase();
    let (columns, rest, most) = match (kind.as_str(), rest) {
        ("excel", rest) => (None, rest, 3),
        ("delimited", rest) => (Some(Columns::Delimited), rest, 4),
        ("fixed", [ends, rest @ ..]) => (Some(Columns::Fixed(widths(ends)?)), rest, 4),
        ("fixed", []) => return Err(invalid("a fixed file needs the ends of its columns")),
        _ => {
            return Err(invalid(
                "the type must be \"delimited\", \"fixed\" or \"excel\"",
            ));
        }
    };
    if rest.len() > most {
        return Err(wrong_arity(NAME, "1 to 7", args.len()));
    }
    let options = TableOptions {
        rows: span(rest.first())?,
        cols: span(rest.get(1))?,
        decimal_comma: match rest.get(3).map(string_ref).transpose()? {
            None | Some(".") => false,
            Some(",") => true,
            Some(_) => return Err(invalid("the decimal symbol must be \".\" or \",\"")),
        },
    };
    let table = match columns {
        Some(columns) => mathcrab_io::read_table(policy, path, &columns, &options),
        None => first_sheet(policy, path).and_then(|table| options.select(&table)),
    };
    let mut table = table.map_err(failed(NAME))?;
    if let Some(fill) = rest.get(2) {
        fill_empty(&mut table, fill)?;
    }
    io_matrix_to_value(&table)
}

fn first_sheet(policy: &IoPolicy, path: &str) -> Result<Matrix, IoError> {
    mathcrab_io::read_excel(policy, path, "[1]")
}

fn fill_empty(table: &mut Matrix, fill: &Value) -> Result<(), ValueError> {
    let fill = value_to_io_matrix(fill, "READFILE")?;
    let fill = fill.get(0, 0).cloned().unwrap_or(CellValue::Empty);
    for row in 0..table.rows() {
        for col in 0..table.cols() {
            if let Some(cell) = table.get_mut(row, col)
                && cell.is_empty()
            {
                *cell = fill.clone();
            }
        }
    }
    Ok(())
}

fn write_file(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let (path, value) = two_args("WRITEFILE", args)?;
    let path = string_ref(path)?;
    let matrix = value_to_io_matrix(value, "WRITEFILE")?;
    if is_workbook(path) {
        mathcrab_io::write_excel(policy, path, &[ExcelSheet::new("Sheet1", matrix)])
    } else {
        mathcrab_io::write_table(policy, path, &matrix)
    }
    .map_err(failed("WRITEFILE"))?;
    Ok(value.clone())
}

fn binary_type(value: &Value) -> Result<BinaryType, ValueError> {
    BinaryType::from_name(string_ref(value)?).ok_or_else(|| {
        invalid("the type must be byte, uint16, uint32, int16, int32, float or double")
    })
}

/// 0 for the least significant byte first, 1 for the most significant one.
fn is_big_endian(value: &Value) -> Result<bool, ValueError> {
    match real_integer(value)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid("endian must be 0 or 1")),
    }
}

fn read_bin(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let [path, number, rest @ ..] = args else {
        return Err(wrong_arity("READBIN", "2 to 6", args.len()));
    };
    if rest.len() > 4 {
        return Err(wrong_arity("READBIN", "2 to 6", args.len()));
    }
    let size = |value: &Value| {
        usize::try_from(nonnegative_integer(value)?).map_err(|_| invalid("the number is too large"))
    };
    let options = BinaryReadOptions {
        number: binary_type(number)?,
        big_endian: rest.first().map_or(Ok(false), is_big_endian)?,
        cols: rest.get(1).map_or(Ok(1), count)?,
        skip: rest.get(2).map_or(Ok(0), size)?,
        max_rows: rest.get(3).map(size).transpose()?.filter(|&rows| rows > 0),
    };
    let matrix =
        mathcrab_io::read_binary(policy, string_ref(path)?, &options).map_err(failed("READBIN"))?;
    io_matrix_to_value(&matrix)
}

fn write_bin(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let [path, number, endian, value] = args else {
        return Err(wrong_arity("WRITEBIN", "4", args.len()));
    };
    let matrix = value_to_io_matrix(value, "WRITEBIN")?;
    let (number, big_endian) = (binary_type(number)?, is_big_endian(endian)?);
    mathcrab_io::write_binary(policy, string_ref(path)?, &matrix, number, big_endian)
        .map_err(failed("WRITEBIN"))?;
    real_f64(0.0)
}

fn wav_info(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let path = string_ref(one_arg("GETWAVINFO", args)?)?;
    let info = mathcrab_io::read_wav_info(policy, path).map_err(failed("GETWAVINFO"))?;
    Value::vector(vec![
        real_f64(info.channels.into())?,
        real_f64(info.sample_rate.into())?,
        real_f64(info.bits.into())?,
        real_f64(info.bytes_per_second.into())?,
    ])
}

fn read_wav(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let path = string_ref(one_arg("READWAV", args)?)?;
    let samples = mathcrab_io::read_wav(policy, path).map_err(failed("READWAV"))?;
    io_matrix_to_value(&samples)
}

fn write_wav(policy: &IoPolicy, args: &[Value]) -> Result<Value, ValueError> {
    let [path, rate, bits, value] = args else {
        return Err(wrong_arity("WRITEWAV", "4", args.len()));
    };
    let matrix = value_to_io_matrix(value, "WRITEWAV")?;
    let too_large = |_| invalid("the number is too large");
    let rate = u32::try_from(count(rate)?).map_err(too_large)?;
    let bits = u16::try_from(count(bits)?).map_err(too_large)?;
    mathcrab_io::write_wav(policy, string_ref(path)?, &matrix, rate, bits)
        .map_err(failed("WRITEWAV"))?;
    real_f64(0.0)
}
