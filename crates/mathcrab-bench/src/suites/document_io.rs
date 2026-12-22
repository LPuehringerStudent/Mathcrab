//! Worksheet reading, writing, import and text export.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use mathcrab_document::{
    from_mcrab_str, read_mcdx_bytes_with_report, to_mcrab_string, worksheet_to_html,
    worksheet_to_rtf,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::{SHOWCASES, showcase, showcase_source, text};
use crate::runner::{Benchmark, timed};

/// Math regions in the synthetic `.mcdx` package.
const MCDX_REGIONS: usize = 200;

pub(super) fn benchmarks() -> Vec<Benchmark> {
    let mut benchmarks = Vec::new();
    for name in SHOWCASES {
        benchmarks.push(Benchmark::new(
            format!("document_io/mcrab_read/{name}"),
            move || {
                let source = showcase_source(name)?;
                Ok(timed(move || from_mcrab_str(&source)))
            },
        ));
        benchmarks.push(Benchmark::new(
            format!("document_io/mcrab_write/{name}"),
            move || {
                let worksheet = showcase(name)?;
                Ok(timed(move || to_mcrab_string(&worksheet)))
            },
        ));
        benchmarks.push(Benchmark::new(
            format!("document_io/html_export/{name}"),
            move || {
                let worksheet = showcase(name)?;
                Ok(timed(move || {
                    Ok::<_, String>(worksheet_to_html(&worksheet))
                }))
            },
        ));
        benchmarks.push(Benchmark::new(
            format!("document_io/rtf_export/{name}"),
            move || {
                let worksheet = showcase(name)?;
                Ok(timed(move || Ok::<_, String>(worksheet_to_rtf(&worksheet))))
            },
        ));
    }
    benchmarks.push(Benchmark::new(
        format!("document_io/mcdx_import/synthetic_{MCDX_REGIONS}"),
        || {
            let package = synthetic_mcdx()?;
            let report = read_mcdx_bytes_with_report(&package).map_err(text)?;
            if report.worksheet.regions().len() != MCDX_REGIONS || !report.warnings.is_empty() {
                return Err("synthetic .mcdx did not import cleanly".into());
            }
            Ok(timed(move || read_mcdx_bytes_with_report(&package)))
        },
    ));
    benchmarks
}

/// Build a package of `x_n := (n + 2 · x_{n-1}²) / 3` definitions.
fn synthetic_mcdx() -> Result<Vec<u8>, String> {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50"><regions>"#,
    );
    for n in 0..MCDX_REGIONS {
        let previous = if n == 0 {
            "<ml:real>1</ml:real>".into()
        } else {
            format!("<ml:id>x{}</ml:id>", n - 1)
        };
        let top = n * 24;
        let _ = write!(
            xml,
            r#"<region region-id="{n}" top="{top}" left="36"><math><ml:define><ml:id>x{n}</ml:id><ml:apply><ml:div/><ml:apply><ml:plus/><ml:real>{n}</ml:real><ml:apply><ml:mult/><ml:real>2</ml:real><ml:apply><ml:pow/>{previous}<ml:real>2</ml:real></ml:apply></ml:apply></ml:apply><ml:real>3</ml:real></ml:apply></ml:define></math></region>"#
        );
    }
    xml.push_str("</regions></worksheet>");

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("[Content_Types].xml", "<Types/>"),
        ("mathcad/worksheet.xml", &xml),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .map_err(text)?;
        writer.write_all(content.as_bytes()).map_err(text)?;
    }
    Ok(writer.finish().map_err(text)?.into_inner())
}
