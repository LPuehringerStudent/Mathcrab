//! WP-43 expanded `.mcdx` importer tests: full `math50`/`worksheet50`
//! coverage, settings import, rich text + inline math, plots, containers,
//! structured warnings, and canonical `.mcrab` round-trips.

use std::io::{Cursor, Write};

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Environment, Expr, IntegralAlgorithm, IterationBounds,
    LimitDirection, LogicalOp, Number, ProgramStep, Statement, SymbolicKeyword, Value,
};
use mathcrab_document::mcdx::{McdxWarningKind, read_mcdx_bytes, read_mcdx_bytes_with_report};
use mathcrab_document::mcrab::{from_mcrab_str, to_mcrab_string};
use mathcrab_document::{
    ComplexDisplay, GridSize, HeaderFooterContent, HeaderFooterField, HeaderFooterItem,
    HeaderFooterRichText, HeaderFooterRun, HeaderFooterRunContent, ImageFormat, ImageSource,
    InlineNode, ListKind, NumberStyle, Radix, RegionKind, SolveBlockRole, TextAlignment,
    TextRunStyle, TextScript, UnitSystem,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const PNG_1X1_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn decode_base64(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        } as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    out
}

fn build_zip(parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in parts {
            writer.start_file(*name, options).expect("start zip entry");
            writer.write_all(data).expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

fn xaml_package(xaml: &str) -> Vec<u8> {
    build_zip(&[("Xaml/Document.xaml", xaml.as_bytes().to_vec())])
}

const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50"
           xmlns:u="http://schemas.mathsoft.com/units10">
  <regions>{regions}</regions>
</worksheet>"#
    )
}

fn math_region(y: f32, inner: &str) -> String {
    format!(r#"<region region-id="m{y}" top="{y}" left="0"><math>{inner}</math></region>"#)
}

fn parse_math(inner: &str) -> Statement {
    let xml = worksheet_xml(&math_region(0.0, inner));
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    match read_mcdx_bytes(&archive).unwrap().regions()[0].kind.clone() {
        RegionKind::Math(statement) => statement,
        other => panic!("expected math region, got {other:?}"),
    }
}

fn eval_expr(statement: Statement) -> Value {
    let mut env = Environment::new();
    match statement {
        Statement::Define { name, expr } => {
            env.exec(&Statement::Define { name, expr }).unwrap();
            Value::Undefined
        }
        other => env.exec(&other).unwrap(),
    }
}

const FULL_WORKSHEET_REGIONS: &str = r##"
<region region-id="1" top="10" left="0">
  <math>
    <ml:define><ml:id>x</ml:id><ml:real>3</ml:real></ml:define>
  </math>
</region>
<region region-id="2" top="20" left="0">
  <math>
    <ml:define><ml:id>y</ml:id><ml:real>4</ml:real></ml:define>
  </math>
</region>
<region region-id="3" top="30" left="0">
  <math>
    <ml:eval>
      <ml:apply>
        <ml:integral algorithm="romberg" auto-algorithm="false"/>
        <ml:lambda>
          <ml:boundVars><ml:id>t</ml:id></ml:boundVars>
          <ml:apply><ml:pow/><ml:id>t</ml:id><ml:real>2</ml:real></ml:apply>
        </ml:lambda>
        <ml:lowerBound><ml:real>0</ml:real></ml:lowerBound>
        <ml:upperBound><ml:real>3</ml:real></ml:upperBound>
        <ml:algorithm>romberg</ml:algorithm>
      </ml:apply>
      <ml:unitOverride><ml:placeholder/></ml:unitOverride>
    </ml:eval>
  </math>
</region>
<region region-id="4" top="40" left="0">
  <math>
    <ml:apply>
      <ml:derivative/>
      <ml:lambda>
        <ml:boundVars><ml:id>x</ml:id></ml:boundVars>
        <ml:apply><ml:pow/><ml:id>x</ml:id><ml:real>3</ml:real></ml:apply>
      </ml:lambda>
      <ml:degree><ml:real>2</ml:real></ml:degree>
    </ml:apply>
  </math>
</region>
<region region-id="5" top="50" left="0">
  <math>
    <ml:apply>
      <ml:partDerivative/>
      <ml:lambda>
        <ml:boundVars><ml:id>y</ml:id></ml:boundVars>
        <ml:apply><ml:mult/><ml:id>x</ml:id><ml:apply><ml:pow/><ml:id>y</ml:id><ml:real>2</ml:real></ml:apply></ml:apply>
      </ml:lambda>
      <ml:degree><ml:placeholder/></ml:degree>
    </ml:apply>
  </math>
</region>
<region region-id="6" top="60" left="0">
  <math>
    <ml:eval>
      <ml:apply>
        <ml:summation/>
        <ml:lambda>
          <ml:boundVars><ml:id>k</ml:id></ml:boundVars>
          <ml:id>k</ml:id>
        </ml:lambda>
        <ml:lowerBound><ml:real>1</ml:real></ml:lowerBound>
        <ml:upperBound><ml:real>4</ml:real></ml:upperBound>
      </ml:apply>
      <ml:unitOverride><ml:placeholder/></ml:unitOverride>
    </ml:eval>
  </math>
</region>
<region region-id="7" top="70" left="0">
  <math>
    <ml:eval>
      <ml:apply>
        <ml:product/>
        <ml:lambda>
          <ml:boundVars><ml:id>k</ml:id></ml:boundVars>
          <ml:id>k</ml:id>
        </ml:lambda>
        <ml:lowerBound><ml:real>1</ml:real></ml:lowerBound>
        <ml:upperBound><ml:real>5</ml:real></ml:upperBound>
      </ml:apply>
      <ml:unitOverride><ml:placeholder/></ml:unitOverride>
    </ml:eval>
  </math>
</region>
<region region-id="8" top="80" left="0">
  <math>
    <ml:apply>
      <ml:limit direction="right"/>
      <ml:lambda>
        <ml:boundVars><ml:id>t</ml:id></ml:boundVars>
        <ml:apply><ml:div/><ml:real>1</ml:real><ml:id>t</ml:id></ml:apply>
      </ml:lambda>
      <ml:real>0</ml:real>
    </ml:apply>
  </math>
</region>
<region region-id="9" top="90" left="0">
  <math>
    <ml:apply>
      <ml:gradient/>
      <ml:sequence><ml:id>x</ml:id><ml:id>y</ml:id></ml:sequence>
      <ml:apply>
        <ml:plus/>
        <ml:apply><ml:pow/><ml:id>x</ml:id><ml:real>2</ml:real></ml:apply>
        <ml:apply><ml:pow/><ml:id>y</ml:id><ml:real>2</ml:real></ml:apply>
      </ml:apply>
    </ml:apply>
  </math>
</region>
<region region-id="10" top="100" left="0">
  <math>
    <ml:globalDefine>
      <ml:id>g_const</ml:id>
      <ml:real>7</ml:real>
    </ml:globalDefine>
  </math>
</region>
<region region-id="11" top="110" left="0">
  <math>
    <ml:eval>
      <ml:program>
        <ml:localDefine><ml:id>s</ml:id><ml:real>0</ml:real></ml:localDefine>
        <ml:for>
          <ml:id>i</ml:id>
          <ml:range><ml:real>1</ml:real><ml:real>4</ml:real></ml:range>
          <ml:program>
            <ml:localDefine><ml:id>s</ml:id><ml:apply><ml:plus/><ml:id>s</ml:id><ml:id>i</ml:id></ml:apply></ml:localDefine>
          </ml:program>
        </ml:for>
        <ml:while>
          <ml:apply><ml:lessThan/><ml:id>s</ml:id><ml:real>12</ml:real></ml:apply>
          <ml:program>
            <ml:localDefine><ml:id>s</ml:id><ml:apply><ml:plus/><ml:id>s</ml:id><ml:real>10</ml:real></ml:apply></ml:localDefine>
          </ml:program>
        </ml:while>
        <ml:tryCatch>
          <ml:program>
            <ml:localDefine><ml:id>boom</ml:id><ml:apply><ml:div/><ml:real>1</ml:real><ml:real>0</ml:real></ml:apply></ml:localDefine>
          </ml:program>
          <ml:program>
            <ml:localDefine><ml:id>s</ml:id><ml:apply><ml:plus/><ml:id>s</ml:id><ml:real>5</ml:real></ml:apply></ml:localDefine>
          </ml:program>
        </ml:tryCatch>
        <ml:if>
          <ml:test><ml:apply><ml:greaterThan/><ml:id>s</ml:id><ml:real>0</ml:real></ml:apply></ml:test>
          <ml:then><ml:program><ml:return><ml:id>s</ml:id></ml:return></ml:program></ml:then>
          <ml:elseif>
            <ml:test><ml:apply><ml:equal/><ml:id>s</ml:id><ml:real>0</ml:real></ml:apply></ml:test>
            <ml:then><ml:program><ml:return><ml:real>0</ml:real></ml:return></ml:program></ml:then>
          </ml:elseif>
          <ml:alsoif>
            <ml:test><ml:real>0</ml:real></ml:test>
            <ml:then><ml:program><ml:return><ml:real>-5</ml:real></ml:return></ml:program></ml:then>
          </ml:alsoif>
          <ml:else><ml:program><ml:return><ml:apply><ml:neg/><ml:real>1</ml:real></ml:apply></ml:return></ml:program></ml:else>
        </ml:if>
      </ml:program>
      <ml:unitOverride><ml:placeholder/></ml:unitOverride>
    </ml:eval>
  </math>
</region>
<region region-id="12" top="120" left="0">
  <math>
    <ml:define>
      <ml:id>A</ml:id>
      <ml:matrix rows="2" cols="2">
        <ml:real>1</ml:real><ml:real>3</ml:real><ml:real>2</ml:real><ml:real>4</ml:real>
      </ml:matrix>
    </ml:define>
  </math>
</region>
<region region-id="13" top="130" left="0">
  <math>
    <ml:apply><ml:factorial/><ml:real>5</ml:real></ml:apply>
  </math>
</region>
<region region-id="14" top="140" left="0">
  <math>
    <ml:apply><ml:percent/><ml:real>50</ml:real></ml:apply>
  </math>
</region>
<region region-id="15" top="150" left="0">
  <math>
    <ml:apply><ml:conjugate/><ml:complex><ml:real>3</ml:real><ml:imag>4</ml:imag></ml:complex></ml:apply>
  </math>
</region>
<region region-id="16" top="160" left="0">
  <math>
    <ml:apply><ml:determinant/><ml:id>A</ml:id></ml:apply>
  </math>
</region>
<region region-id="17" top="170" left="0">
  <math>
    <ml:apply><ml:transpose/><ml:id>A</ml:id></ml:apply>
  </math>
</region>
<region region-id="18" top="180" left="0">
  <math>
    <ml:apply><ml:matrow/><ml:id>A</ml:id><ml:real>0</ml:real></ml:apply>
  </math>
</region>
<region region-id="19" top="190" left="0">
  <math>
    <ml:apply><ml:matcol/><ml:id>A</ml:id><ml:real>1</ml:real></ml:apply>
  </math>
</region>
<region region-id="20" top="200" left="0">
  <math>
    <ml:apply><ml:vectorize/><ml:apply><ml:id>sin</ml:id><ml:sequence><ml:real>0</ml:real></ml:sequence></ml:apply></ml:apply>
  </math>
</region>
<region region-id="21" top="210" left="0">
  <math>
    <ml:apply><ml:vectorSum/><ml:matrix rows="3" cols="1"><ml:real>1</ml:real><ml:real>2</ml:real><ml:real>3</ml:real></ml:matrix></ml:apply>
  </math>
</region>
<region region-id="22" top="220" left="0">
  <math>
    <ml:apply><ml:polar/><ml:real>2</ml:real><ml:real>90</ml:real></ml:apply>
  </math>
</region>
<region region-id="23" top="230" left="0">
  <math>
    <ml:apply><ml:elementOf/><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply>
  </math>
</region>
<region region-id="24" top="240" left="0">
  <math>
    <ml:apply><ml:xor/><ml:real>1</ml:real><ml:real>0</ml:real></ml:apply>
  </math>
</region>
<region region-id="25" top="250" left="0">
  <math>
    <ml:define>
      <ml:id>B</ml:id>
      <ml:apply>
        <ml:matrow/>
        <ml:id>A</ml:id>
        <ml:real>0</ml:real>
      </ml:apply>
    </ml:define>
  </math>
</region>
<region region-id="26" top="260" left="0">
  <math>
    <ml:apply>
      <ml:crossProduct/>
      <ml:matrix rows="3" cols="1"><ml:real>1</ml:real><ml:real>0</ml:real><ml:real>0</ml:real></ml:matrix>
      <ml:matrix rows="3" cols="1"><ml:real>0</ml:real><ml:real>1</ml:real><ml:real>0</ml:real></ml:matrix>
    </ml:apply>
  </math>
</region>
<region region-id="27" top="270" left="0">
  <math>
    <ml:symEval hide-lhs="true">
      <ml:apply><ml:pow/><ml:id>x</ml:id><ml:real>2</ml:real></ml:apply>
      <ml:command><ml:id>expand</ml:id></ml:command>
      <ml:command><ml:id>float</ml:id><ml:real>5</ml:real></ml:command>
      <ml:command><ml:placeholder/></ml:command>
      <ml:symResult><ml:id>x</ml:id></ml:symResult>
    </ml:symEval>
  </math>
</region>
<region region-id="28" top="280" left="0">
  <math>
    <ml:apply>
      <ml:Find/>
      <ml:sequence><ml:id>x</ml:id><ml:id>y</ml:id></ml:sequence>
    </ml:apply>
  </math>
</region>
<region region-id="29" top="290" left="0">
  <math>
    <ml:apply>
      <ml:Minimize/>
      <ml:sequence><ml:id>x</ml:id></ml:sequence>
    </ml:apply>
  </math>
</region>
<region region-id="30" top="300" left="0">
  <math>
    <ml:apply>
      <ml:Maximize/>
      <ml:sequence><ml:id>x</ml:id></ml:sequence>
    </ml:apply>
  </math>
</region>
<region region-id="31" top="310" left="0">
  <math>
    <ml:apply>
      <ml:Minerr/>
      <ml:sequence><ml:id>x</ml:id></ml:sequence>
    </ml:apply>
  </math>
</region>
<region region-id="32" top="320" left="0">
  <math>
    <ml:apply>
      <ml:Odesolve method="adaptive"/>
      <ml:sequence><ml:real>0</ml:real><ml:real>1</ml:real></ml:sequence>
    </ml:apply>
  </math>
</region>
<region region-id="33" top="330" left="0">
  <math>
    <ml:apply><ml:polyroots/><ml:matrix rows="3" cols="1"><ml:real>1</ml:real><ml:real>-3</ml:real><ml:real>2</ml:real></ml:matrix></ml:apply>
  </math>
</region>
<region region-id="34" top="340" left="0" width="320" height="80">
  <math>
    <ml:eval>
      <ml:real>12</ml:real>
    </ml:eval>
    <resultFormat>
      <scientific precision="2" show-trailing-zeros="true" use-e-notation="true"/>
    </resultFormat>
  </math>
</region>
<region region-id="35" top="430" left="0" width="360" height="90">
  <text>
    <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
      <Paragraph TextAlignment="Center">
        <Run FontWeight="Bold" FontSize="14" Foreground="#FFCC0000">Bold </Run>
        <Run FontStyle="Italic" Typography.Variants="Subscript">sub</Run>
        <Hyperlink NavigateUri="https://example.com/docs">link</Hyperlink>
        <LineBreak/>
        <Run>Tail</Run>
      </Paragraph>
      <List MarkerStyle="Decimal">
        <ListItem><Paragraph><Run>First</Run></Paragraph></ListItem>
        <ListItem><Paragraph><Run>Second</Run></Paragraph></ListItem>
      </List>
    </FlowDocument>
    <regions>
      <region region-id="350" text-caret-position="5">
        <math><ml:real>42</ml:real></math>
      </region>
    </regions>
  </text>
</region>
<region region-id="36" top="540" left="0">
  <text item-idref="rIdPkg1"><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/></text>
</region>
<region region-id="37" top="560" left="40" width="400" height="300">
  <plot show-axis-expressions="true">
    <xyPlot equal-scale="true">
      <plotTitle display="true"><title><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Parabola</Run></Paragraph></FlowDocument></title></plotTitle>
      <axes>
        <xAxis rank="1">
          <axisLine position="origin"/>
          <axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="true" color="#FFA1A3A6"/><tickMarks display="true"/></axisGrid>
          <axisLabel><title><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Time</Run></Paragraph></FlowDocument></title></axisLabel>
          <xyDomain scale-type="linear" auto-scale="false">
            <startValue><ml:real>-5</ml:real></startValue>
            <secondTickValue><ml:real>1</ml:real></secondTickValue>
            <endValue><ml:real>5</ml:real></endValue>
          </xyDomain>
          <plotEquations><plotEquation><math><ml:id>x</ml:id></math><math><ml:placeholder/></math></plotEquation></plotEquations>
        </xAxis>
        <yAxis rank="1">
          <axisLine position="origin"/>
          <axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="true"/><tickMarks display="true"/></axisGrid>
          <xyDomain scale-type="linear" auto-scale="false">
            <startValue><ml:real>0</ml:real></startValue>
            <endValue><ml:real>25</ml:real></endValue>
          </xyDomain>
          <plotEquations><plotEquation><math><ml:apply><ml:pow/><ml:id>x</ml:id><ml:real>2</ml:real></ml:apply></math><math><ml:placeholder/></math></plotEquation></plotEquations>
        </yAxis>
      </axes>
      <traces>
        <trace num-of-points="100">
          <traceStyle color="#FF1F77B4" line-style="Dash" line-weight="2" symbol="none">lines</traceStyle>
          <traceLabel>x^2</traceLabel>
        </trace>
      </traces>
      <legend display="true" position="top-right"/>
    </xyPlot>
  </plot>
</region>
<region region-id="38" top="870" left="40" width="300" height="300">
  <plot show-axis-expressions="false">
    <polarPlot>
      <axes>
        <angularAxis rank="1">
          <axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid>
          <angularDomain scale-type="linear" auto-scale="false">
            <startValue><ml:real>0</ml:real></startValue>
            <endValue><ml:real>360</ml:real></endValue>
          </angularDomain>
          <plotEquations><plotEquation><math><ml:placeholder/></math><math><ml:placeholder/></math></plotEquation></plotEquations>
        </angularAxis>
        <radialAxis rank="1">
          <axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid>
          <radialDomain scale-type="linear" auto-scale="true">
            <startValue><ml:placeholder/></startValue>
            <endValue><ml:placeholder/></endValue>
          </radialDomain>
          <plotEquations><plotEquation><math><ml:apply><ml:id>sin</ml:id><ml:id>theta</ml:id></ml:apply></math><math><ml:placeholder/></math></plotEquation></plotEquations>
        </radialAxis>
      </axes>
      <traces><trace><traceStyle color="#FF2CA02C" line-style="Solid" line-weight="1" symbol="circle">lines</traceStyle><traceLabel>sin</traceLabel></trace></traces>
    </polarPlot>
  </plot>
</region>
<region region-id="39" top="1180" left="40" width="300" height="200">
  <plot>
    <contourPlot equal-scale="true">
      <axes>
        <xAxis rank="1"><axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid><xyDomain scale-type="linear" auto-scale="false"><startValue><ml:real>-2</ml:real></startValue><endValue><ml:real>2</ml:real></endValue></xyDomain></xAxis>
        <yAxis rank="1"><axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid><xyDomain scale-type="linear" auto-scale="false"><startValue><ml:real>-2</ml:real></startValue><endValue><ml:real>2</ml:real></endValue></xyDomain></yAxis>
        <zAxis rank="1"><axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid><zDomain scale-type="linear" auto-scale="true"><startValue><ml:placeholder/></startValue><endValue><ml:placeholder/></endValue></zDomain></zAxis>
      </axes>
      <contour color-scheme="rainbow" show-lables="true"/>
      <plotEquation><math><ml:apply><ml:mult/><ml:id>x</ml:id><ml:id>y</ml:id></ml:apply></math><math><ml:placeholder/></math></plotEquation>
    </contourPlot>
  </plot>
</region>
<region region-id="40" top="1400" left="0" width="500" height="120">
  <Area IsCollapsed="true" IsBorderVisible="true" AreaHeight="144">
    <regions>
      <region region-id="401" top="10" left="0">
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Area note</Run></Paragraph></FlowDocument></text>
      </region>
      <region region-id="402" top="40" left="0">
        <math><ml:apply><ml:plus/><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply></math>
      </region>
    </regions>
    <ProtectionData Password="hunter2" ShowTimestamp="false" ProtectionLevel="Selection"/>
  </Area>
</region>
<region region-id="41" top="1560" left="0">
  <pageBreak/>
</region>
<region region-id="42" top="1600" left="40" width="72" height="36">
  <picture><png item-idref="rIdImage1" display-width="96" display-height="48"/></picture>
</region>
<region region-id="43" top="1660" left="0">
  <spec-table>
    <math><ml:define><ml:id>v</ml:id><ml:apply><ml:scale/><ml:matrix rows="3" cols="1"><ml:real>1</ml:real><ml:real>2</ml:real><ml:real>3</ml:real></ml:matrix><ml:placeholder/></ml:apply></ml:define></math>
    <math><ml:define><ml:id>w</ml:id><ml:apply><ml:scale/><ml:matrix rows="3" cols="1"><ml:real>4</ml:real><ml:real>5</ml:real><ml:real>6</ml:real></ml:matrix><ml:placeholder/></ml:apply></ml:define></math>
  </spec-table>
</region>
<region region-id="44" top="1720" left="0">
  <solveblock>
    <regions>
      <region region-id="441" solve-block-category="guess-value" top="0" left="0">
        <math><ml:define><ml:id>sx</ml:id><ml:real>2</ml:real></ml:define></math>
      </region>
      <region region-id="442" solve-block-category="constraint" top="20" left="0">
        <math><ml:apply><ml:equal/><ml:id>sx</ml:id><ml:real>2</ml:real></ml:apply></math>
      </region>
      <region region-id="443" solve-block-category="solver" top="40" left="0">
        <math><ml:apply><ml:Find/><ml:id>sx</ml:id></ml:apply></math>
      </region>
    </regions>
  </solveblock>
</region>
<region region-id="45" top="1820" left="0">
  <reference href="lib/helper.mcdx" last-saved-date="01/01/2026 01:00:00" used-cache="false" disable-calc="true"/>
</region>
<region region-id="46" top="1860" left="0">
  <excelComponent resultRef="9"><regions/></excelComponent>
</region>
<region region-id="47" top="1900" left="0">
  <chartComponent resultRef="10"><regions/></chartComponent>
</region>
<region region-id="48" top="1940" left="0">
  <oleObject item-idref="rIdOle" AutoResize="true"/>
</region>
<region region-id="49" top="1980" left="0">
  <math><ml:apply><ml:plus/><ml:ComboBoxControl rows="1" cols="1"/><ml:real>2</ml:real></ml:apply></math>
</region>
<region region-id="50" top="2020" left="40" width="300" height="260">
  <plot>
    <plot3D equal-scale="false">
      <traces><trace3D><traceStyle color="#FF1F77B4" line-style="Solid" line-weight="1" symbol="none">surface</traceStyle><traceLabel>xy</traceLabel></trace3D></traces>
      <axes>
        <xAxis rank="1"><axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid><xyDomain scale-type="linear" auto-scale="true"><startValue><ml:placeholder/></startValue><endValue><ml:placeholder/></endValue></xyDomain></xAxis>
        <yAxis rank="1"><axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid><xyDomain scale-type="linear" auto-scale="true"><startValue><ml:placeholder/></startValue><endValue><ml:placeholder/></endValue></xyDomain></yAxis>
        <zAxis rank="1"><axisLine position="origin"/><axisGrid><gridFrequency>2</gridFrequency><gridLabels display="true"/><gridLines display="false"/><tickMarks display="true"/></axisGrid><zDomain scale-type="linear" auto-scale="true"><startValue><ml:placeholder/></startValue><endValue><ml:placeholder/></endValue></zDomain></zAxis>
      </axes>
      <plotEquations><plotEquation><math><ml:apply><ml:mult/><ml:id>x</ml:id><ml:id>y</ml:id></ml:apply></math></plotEquation></plotEquations>
      <CameraType>Orthographic</CameraType>
    </plot3D>
  </plot>
</region>
"##;

fn full_fixture() -> Vec<u8> {
    let header = r#"<?xml version="1.0" encoding="UTF-8"?>
<header xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="501" top="10" left="10">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Page </Run></Paragraph></FlowDocument></text>
        <pageNumber template="Page #"/>
      </fieldText>
    </region>
    <region region-id="502" top="20" left="100">
      <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Header title</Run></Paragraph></FlowDocument></text>
    </region>
    <region region-id="503" top="30" left="200">
      <math><ml:real>7</ml:real></math>
    </region>
  </regions>
</header>"#;
    let footer = r#"<?xml version="1.0" encoding="UTF-8"?>
<footer xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="504" top="10" left="10">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>File: </Run></Paragraph></FlowDocument></text>
        <fileName/>
      </fieldText>
    </region>
    <region region-id="505" top="20" left="100">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Saved: </Run></Paragraph></FlowDocument></text>
        <dateSaved template="yyyy_mm_dd"/>
      </fieldText>
    </region>
  </regions>
</footer>"#;
    let calculation = r#"<?xml version="1.0" encoding="utf-8"?>
<calculation cache-worksheet="true" xmlns="http://schemas.ptc.com/mathcad/settings/calculation10">
  <builtInVariables array-origin="1" convergence-tolerance="0.00001" constraint-tolerance="0.0002" random-seed="9" prn-precision="6" prn-col-width="12"/>
  <calculationBehavior automatic-recalculation="false" strings-use-origin="true" matrix-strict-singularity-check="true" exact-boolean="true" units-in-symbolics="true" constants-in-symbolics="true" symbolic-engine="axiom" bin-oct-hex-mode="true" zero-over-zero="0"/>
  <units><customUnitSystem base-unit-system="us"><baseUnits><unit unit-name="foot" quantity-name="length"/></baseUnits><derivedUnits><unit unit-name="psi" quantity-name="pressure"/></derivedUnits></customUnitSystem><currentUnitSystem name="us"/></units>
</calculation>"#;
    let presentation = r##"<?xml version="1.0" encoding="utf-8"?>
<presentation xmlns:ws="http://schemas.mathsoft.com/worksheet50" xmlns="http://schemas.ptc.com/mathcad/settings/presentation10">
  <pageModel paper-code="A4" grid-size="Fine" orientation="Landscape" margin-type="Custom" page-margin="18,18,18,18" show-page-frame="true" show-hf-grid="true" useMajorGridLines="true" page-background-color="#FFECECEC" starting-page-number="5" total-pages-offset="2" is-first-page-header-footer-different="true"/>
  <mathRendering>
    <ws:results>
      <general precision="6" show-trailing-zeros="true" radix="dec" imaginary-value="j" exponential-threshold="4" zero-threshold="20" complex-threshold="12"/>
      <matrix size="3,4" offset="1,2" show-indices="true" expand-nested-arrays="true"/>
      <ws:unit format-units="false" simplify-units="false" fractional-unit-exponent="true"/>
    </ws:results>
  </mathRendering>
</presentation>"##;
    let worksheet_rels = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<Relationships xmlns="{RELS_NS}">
  <Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="/mathcad/media/image1.png" Id="rIdImage1"/>
  <Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/flowDocument" Target="/mathcad/xaml/FlowDocument36.XamlPackage" Id="rIdPkg1"/>
</Relationships>"#
    );
    let package = xaml_package(
        r#"<Section xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xml:space="preserve"><Paragraph><Run FontWeight="Bold">Packaged </Run><Run>text</Run></Paragraph></Section>"#,
    );
    let worksheet = worksheet_xml(FULL_WORKSHEET_REGIONS);
    build_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#
                .to_vec(),
        ),
        ("mathcad/worksheet.xml", worksheet.into_bytes()),
        ("mathcad/header.xml", header.as_bytes().to_vec()),
        ("mathcad/footer.xml", footer.as_bytes().to_vec()),
        (
            "mathcad/settings/calculation.xml",
            calculation.as_bytes().to_vec(),
        ),
        (
            "mathcad/settings/presentation.xml",
            presentation.as_bytes().to_vec(),
        ),
        (
            "mathcad/_rels/worksheet.xml.rels",
            worksheet_rels.into_bytes(),
        ),
        ("mathcad/media/image1.png", decode_base64(PNG_1X1_B64)),
        ("mathcad/xaml/FlowDocument36.XamlPackage", package),
    ])
}

fn contents(items: &[HeaderFooterItem]) -> Vec<HeaderFooterContent> {
    items.iter().map(|item| item.content.clone()).collect()
}

/// Text and fields of one rendered field region.
fn joined(runs: Vec<HeaderFooterRunContent>) -> HeaderFooterContent {
    HeaderFooterContent::RichText(HeaderFooterRichText::new(
        TextAlignment::Left,
        runs.into_iter()
            .map(|content| HeaderFooterRun::new(content, TextRunStyle::default()))
            .collect(),
    ))
}

fn assert_placed_at(items: &[HeaderFooterItem], expected: &[(f32, f32)]) {
    assert_eq!(items.len(), expected.len());
    for (item, (x, y)) in items.iter().zip(expected) {
        let position = item.position.expect("imported position");
        assert!(
            (position.x - x).abs() < 0.01 && (position.y - y).abs() < 0.01,
            "{position:?} instead of ({x}, {y})"
        );
    }
}

#[test]
fn full_synthetic_mcdx_maps_every_region_and_round_trips_mcrab() {
    let archive = full_fixture();
    let report = read_mcdx_bytes_with_report(&archive).expect("full fixture imports");
    let warnings = &report.warnings;
    assert_eq!(warnings.len(), 4, "warnings: {warnings:?}");
    assert!(warnings.iter().any(|warning| {
        warning.element == "excelComponent"
            && warning.kind == McdxWarningKind::UnsupportedControl
            && warning.region_id.as_deref() == Some("46")
    }));
    assert!(
        warnings
            .iter()
            .any(|warning| warning.element == "chartComponent")
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.element == "oleObject")
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.element == "ComboBoxControl")
    );

    let ws = &report.worksheet;
    // 50 top-level regions minus 4 skipped controls.
    assert_eq!(ws.regions().len(), 45, "regions: {:?}", ws.regions().len());

    // Settings from calculation.xml.
    assert_eq!(ws.calculation.origin, 1);
    assert!((ws.calculation.tol - 0.00001).abs() < 1e-12);
    assert!((ws.calculation.ctol - 0.0002).abs() < 1e-12);
    assert_eq!(ws.calculation.random_seed, 9);
    assert!(!ws.calculation.auto_recalculate);
    assert!(ws.calculation.strict_singularity_check);
    assert!(ws.calculation.exact_boolean);
    assert!(ws.calculation.strings_use_origin);
    assert!(ws.calculation.units_in_symbolics);
    assert!(ws.calculation.constants_in_symbolics);
    assert_eq!(
        ws.calculation.zero_over_zero,
        mathcrab_document::ZeroOverZeroPolicy::Zero
    );
    assert_eq!(ws.settings.unit_system, UnitSystem::Us);
    assert_eq!(ws.metadata["source_mcdx"]["cache_worksheet"], true);
    assert_eq!(ws.metadata["source_mcdx"]["prn_precision"], 6);
    assert_eq!(ws.metadata["source_mcdx"]["prn_col_width"], 12);
    assert_eq!(ws.metadata["source_mcdx"]["bin_oct_hex_mode"], true);
    assert_eq!(ws.metadata["source_mcdx"]["symbolic_engine"], "axiom");
    assert_eq!(ws.metadata["source_mcdx"]["custom_unit_base_system"], "us");

    // Settings from presentation.xml.
    assert_eq!(ws.pages.len(), 3);
    assert!((ws.pages[0].width - 841.89).abs() < 0.1);
    assert!((ws.pages[0].height - 595.276).abs() < 0.1);
    assert_eq!(ws.page_presentation.grid_size, GridSize::Fine);
    assert!(ws.page_presentation.show_page_frame);
    assert!(ws.page_presentation.show_hf_grid);
    assert!(ws.page_presentation.show_major_grid);
    assert_eq!(ws.page_presentation.background, Some([0xec; 3]));
    assert_eq!(ws.header_footer.starting_page_number, 5);
    assert_eq!(ws.header_footer.total_pages_offset, 2);
    assert!(ws.header_footer.different_first_page);
    assert_eq!(ws.result_format.number_style, NumberStyle::General);
    assert_eq!(ws.result_format.precision, 6);
    assert!(ws.result_format.show_trailing_zeros);
    assert_eq!(ws.result_format.complex_display, ComplexDisplay::CartesianJ);
    assert_eq!(ws.result_format.exponential_threshold, 4);
    assert_eq!(ws.result_format.zero_threshold, 20);
    assert_eq!(ws.result_format.complex_threshold, 12);
    assert_eq!(ws.result_format.radix, Radix::Decimal);
    assert!(ws.result_format.matrix.expand_nested_arrays);
    assert!(ws.result_format.matrix.show_indices);
    assert_eq!(ws.result_format.matrix.offset.row, 1);
    assert_eq!(ws.result_format.matrix.offset.column, 2);
    assert_eq!(ws.result_format.matrix.size.rows, 3);
    assert_eq!(ws.result_format.matrix.size.columns, 4);
    assert!(!ws.result_format.unit.format_units);
    assert!(!ws.result_format.unit.simplify_units);
    assert!(ws.result_format.unit.fractional_unit_exponent);
    assert_eq!(ws.settings.precision, 6);
    assert_eq!(ws.metadata["source_mcdx"]["paper_code"], "A4");
    assert_eq!(ws.metadata["source_mcdx"]["orientation"], "Landscape");
    assert_eq!(ws.metadata["source_mcdx"]["margin_type"], "Custom");
    assert_eq!(ws.metadata["source_mcdx"]["page_margin"], "18,18,18,18");

    // Header/footer fieldText mapping.
    let field = |field| HeaderFooterRunContent::Field(field);
    let text = |text: &str| HeaderFooterRunContent::Text(text.into());
    assert_eq!(
        contents(&ws.header_footer.header),
        vec![
            joined(vec![text("Page "), field(HeaderFooterField::PageNumber)]),
            HeaderFooterContent::Text("Header title".into()),
            HeaderFooterContent::Math(Statement::Evaluate(Expr::Number(7.0))),
        ]
    );
    assert_eq!(
        contents(&ws.header_footer.footer),
        vec![
            joined(vec![text("File: "), field(HeaderFooterField::FileName)]),
            joined(vec![text("Saved: "), field(HeaderFooterField::SavedDate)]),
        ]
    );
    // DIPs become points measured from the band corner; the metric page puts
    // Prime's header body 0.5 cm × 0.25 cm inside the band.
    let cm = 72.0 / 2.54;
    assert_placed_at(
        &ws.header_footer.header,
        &[
            (0.5 * cm + 7.5, 0.25 * cm + 7.5),
            (0.5 * cm + 75.0, 0.25 * cm + 15.0),
            (0.5 * cm + 150.0, 0.25 * cm + 22.5),
        ],
    );

    let regions = ws.regions();
    let math = |index: usize| match &regions[index].kind {
        RegionKind::Math(statement) => statement.clone(),
        other => panic!("region {index}: expected math, got {other:?}"),
    };

    // Math statements are inserted in XML order for the first 34 regions.
    assert_eq!(
        math(2),
        Statement::Evaluate(Expr::Integral {
            var: "t".into(),
            lower: Box::new(Expr::Number(0.0)),
            upper: Box::new(Expr::Number(3.0)),
            body: Box::new(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("t".into())),
                rhs: Box::new(Expr::Number(2.0)),
            }),
            algorithm: IntegralAlgorithm::Romberg,
        })
    );
    assert_eq!(
        math(3),
        Statement::Evaluate(Expr::Derivative {
            var: "x".into(),
            order: Some(Box::new(Expr::Number(2.0))),
            body: Box::new(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(3.0)),
            }),
        })
    );
    assert_eq!(
        math(4),
        Statement::Evaluate(Expr::PartialDerivative {
            var: "y".into(),
            order: None,
            body: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("y".into())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
            }),
        })
    );
    assert_eq!(
        math(5),
        Statement::Evaluate(Expr::Summation {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(Expr::Number(1.0)),
                upper: Box::new(Expr::Number(4.0)),
            },
            body: Box::new(Expr::Ident("k".into())),
        })
    );
    assert_eq!(
        math(6),
        Statement::Evaluate(Expr::Product {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(Expr::Number(1.0)),
                upper: Box::new(Expr::Number(5.0)),
            },
            body: Box::new(Expr::Ident("k".into())),
        })
    );
    assert_eq!(
        math(7),
        Statement::Evaluate(Expr::Limit {
            var: "t".into(),
            target: Box::new(Expr::Number(0.0)),
            direction: LimitDirection::Right,
            body: Box::new(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Ident("t".into())),
            }),
        })
    );
    let Statement::Evaluate(Expr::Gradient { vars, .. }) = math(8) else {
        panic!("expected gradient");
    };
    assert_eq!(vars, vec!["x".to_string(), "y".to_string()]);
    assert_eq!(
        math(9),
        Statement::GlobalDefine {
            name: "g_const".into(),
            expr: Expr::Number(7.0),
        }
    );

    // Programming: localDefine/for/while/tryCatch/if/elseif/alsoif/else/return.
    let program_statement = math(10);
    let Statement::Evaluate(Expr::Program(steps)) = &program_statement else {
        panic!("expected program statement");
    };
    assert!(
        steps
            .iter()
            .any(|step| matches!(step, ProgramStep::LocalAssign { .. }))
    );
    assert!(
        steps
            .iter()
            .any(|step| matches!(step, ProgramStep::For { .. }))
    );
    assert!(
        steps
            .iter()
            .any(|step| matches!(step, ProgramStep::While { .. }))
    );
    assert!(
        steps
            .iter()
            .any(|step| matches!(step, ProgramStep::Try { .. }))
    );
    let Some(ProgramStep::If { branches, .. }) = steps.last() else {
        panic!("expected final if step");
    };
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].kind, ConditionalBranchKind::ElseIf);
    assert_eq!(branches[1].kind, ConditionalBranchKind::AlsoIf);

    // Matrix definitions and operators.
    assert_eq!(
        math(11),
        Statement::Define {
            name: "A".into(),
            expr: Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![
                    Expr::Number(1.0),
                    Expr::Number(2.0),
                    Expr::Number(3.0),
                    Expr::Number(4.0),
                ],
            },
        }
    );
    assert!(
        matches!(math(12), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "factorial")
    );
    assert!(
        matches!(math(13), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "percent")
    );
    assert!(
        matches!(math(14), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "conjugate")
    );
    assert!(matches!(math(15), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "det"));
    assert!(
        matches!(math(16), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "transpose")
    );
    assert!(
        matches!(math(17), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "matrow")
    );
    assert!(
        matches!(math(18), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "matcol")
    );
    assert!(
        matches!(math(19), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "vectorize")
    );
    assert!(
        matches!(math(20), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "vector_sum")
    );
    assert!(
        matches!(math(21), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "polar")
    );
    assert!(
        matches!(math(22), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "element_of")
    );
    assert!(matches!(math(23), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "xor"));
    assert!(matches!(math(24), Statement::Define { ref name, .. } if name == "B"));
    assert!(
        matches!(math(25), Statement::Evaluate(Expr::Call { ref name, .. }) if name == "cross")
    );

    // Symbolic evaluation + command stack.
    assert_eq!(
        math(26),
        Statement::SymbolicEval {
            expr: Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Number(2.0)),
            },
            keywords: vec![
                SymbolicKeyword {
                    name: "expand".into(),
                    arguments: Vec::new(),
                },
                SymbolicKeyword {
                    name: "float".into(),
                    arguments: vec![Expr::Number(5.0)],
                },
            ],
            hide_lhs: true,
            hide_keywords: false,
        }
    );

    // Solver nodes map to lowercase canonical calls.
    for (index, expected) in [
        (27, "find"),
        (28, "minimize"),
        (29, "maximize"),
        (30, "minerr"),
        (31, "odesolve"),
        (32, "polyroots"),
    ] {
        match math(index) {
            Statement::Evaluate(Expr::Call { name, args }) => {
                assert_eq!(name, expected);
                assert!(!args.is_empty());
            }
            other => panic!("region {index}: expected {expected} call, got {other:?}"),
        }
    }

    // Per-region result format override.
    let override_format = regions[33]
        .result_format
        .as_ref()
        .expect("resultFormat override imported");
    assert_eq!(override_format.number_style, Some(NumberStyle::Scientific));
    assert_eq!(override_format.precision, Some(2));
    assert_eq!(override_format.show_trailing_zeros, Some(true));
    assert_eq!(override_format.use_e_notation, Some(true));

    // Rich text with styles, hyperlink, list, and inline embedded math.
    let RegionKind::RichText(rich) = &regions[34].kind else {
        panic!("expected rich text region, got {:?}", regions[34].kind);
    };
    assert_eq!(rich.paragraphs.len(), 3);
    assert_eq!(rich.paragraphs[0].style.alignment, TextAlignment::Center);
    assert_eq!(rich.paragraphs[1].style.list_kind, ListKind::Numbered);
    assert_eq!(rich.paragraphs[1].style.indent_level, 1);
    let mut saw_subscript = false;
    let mut saw_hyperlink = false;
    let mut embedded_math = None;
    for inline in &rich.paragraphs[0].inlines {
        match inline {
            InlineNode::Run { text, style } => {
                if text.starts_with("Bold") {
                    assert!(style.bold);
                    assert_eq!(style.font_size, Some(10.5));
                    assert_eq!(style.color.as_deref(), Some("#FFCC0000"));
                }
                if text == "sub" {
                    assert!(style.italic);
                    assert_eq!(style.script, TextScript::Subscript);
                    saw_subscript = true;
                }
            }
            InlineNode::Hyperlink { url, runs } => {
                assert_eq!(url, "https://example.com/docs");
                assert_eq!(runs[0].text, "link");
                saw_hyperlink = true;
            }
            InlineNode::EmbeddedMath { id, statement, .. } => {
                embedded_math = Some((*id, statement.clone()));
            }
        }
    }
    assert!(saw_subscript);
    assert!(saw_hyperlink);
    let (embedded_id, embedded_statement) = embedded_math.expect("inline embedded math");
    assert_eq!(embedded_statement, Statement::Evaluate(Expr::Number(42.0)));
    assert!(embedded_id > 0);

    // External XAML package text.
    let RegionKind::RichText(packaged) = &regions[35].kind else {
        panic!("expected packaged rich text, got {:?}", regions[35].kind);
    };
    assert_eq!(packaged.plain_text(), "Packaged text");
    assert!(packaged.paragraphs[0].inlines.iter().any(|inline| matches!(
        inline,
        InlineNode::Run { text, style } if text == "Packaged " && style.bold
    )));

    // XY plot.
    let RegionKind::Plot(xy) = &regions[36].kind else {
        panic!("expected XY plot, got {:?}", regions[36].kind);
    };
    assert_eq!(xy.kind(), mathcrab_plot::PlotKind::Xy);
    assert_eq!(xy.plot.title, "Parabola");
    assert!(xy.equal_scale);
    assert!(xy.show_axis_expressions);
    assert_eq!(xy.plot.x_axes[0].min, Some(-5.0));
    assert_eq!(xy.plot.x_axes[0].max, Some(5.0));
    assert_eq!(xy.plot.x_axes[0].tick_step, Some(1.0));
    assert_eq!(xy.plot.x_axes[0].label.as_deref(), Some("Time"));
    assert_eq!(
        xy.plot.x_axes[0].axis_style,
        mathcrab_plot::AxisStyle::Crossed
    );
    assert_eq!(xy.plot.y_axes[0].min, Some(0.0));
    assert_eq!(xy.plot.y_axes[0].max, Some(25.0));
    assert!(xy.plot.gridlines.x && xy.plot.gridlines.y);
    assert!(xy.plot.legend.visible);
    assert_eq!(
        xy.plot.legend.position,
        mathcrab_plot::LegendPosition::TopRight
    );
    assert_eq!(xy.plot.traces.len(), 1);
    let trace = &xy.plot.traces[0];
    assert_eq!(trace.name.as_deref(), Some("x^2"));
    assert_eq!(trace.line_style, mathcrab_plot::LineStyle::Dashed);
    assert_eq!(trace.thickness, 2.0);
    assert_eq!(trace.color, mathcrab_plot::Color::rgb(0x1F, 0x77, 0xB4));
    assert!(trace.x_expr.is_none());
    assert_eq!(trace.y_expr.as_deref(), Some("(x ^ 2)"));
    assert!(mathcrab_plot::parse_expression(trace.y_expr.as_deref().unwrap()).is_ok());

    // Polar plot.
    let RegionKind::Plot(polar) = &regions[37].kind else {
        panic!("expected polar plot, got {:?}", regions[37].kind);
    };
    assert_eq!(polar.kind(), mathcrab_plot::PlotKind::Polar);
    assert!(!polar.show_axis_expressions);
    assert_eq!(polar.plot.x_axes[0].min, Some(0.0));
    assert_eq!(polar.plot.x_axes[0].max, Some(360.0));
    assert_eq!(polar.plot.traces.len(), 1);
    assert_eq!(polar.plot.traces[0].name.as_deref(), Some("sin"));
    assert_eq!(polar.plot.traces[0].r_expr.as_deref(), Some("sin(theta)"));
    assert!(polar.plot.traces[0].theta_expr.is_none());
    assert!(!polar.plot.gridlines.x && !polar.plot.gridlines.y);

    // Contour plot maps natively to the contour plot kind with its data trace.
    let RegionKind::Plot(contour) = &regions[38].kind else {
        panic!("expected contour plot mapping, got {:?}", regions[38].kind);
    };
    assert_eq!(contour.kind(), mathcrab_plot::PlotKind::Contour);
    assert!(contour.equal_scale);
    assert_eq!(contour.plot.traces.len(), 1);
    assert_eq!(contour.plot.traces[0].data_expr.as_deref(), Some("(x * y)"));
    let contour_spec = contour.plot.contour.as_ref().expect("contour spec");
    assert!(contour_spec.show_labels);
    assert_eq!(contour_spec.colormap, mathcrab_plot::ColorMap::Rainbow);

    // Collapsible Area with protection data and nested regions.
    let RegionKind::Area(area) = &regions[39].kind else {
        panic!("expected Area, got {:?}", regions[39].kind);
    };
    assert!(area.collapsed);
    assert!(area.show_border);
    assert!((area.height - 118.4).abs() < 0.01);
    assert!(area.locked);
    assert_eq!(area.protection_hash.as_deref(), Some("hunter2"));
    assert_eq!(area.children.len(), 2);
    assert_eq!(area.children[0].kind, RegionKind::Text("Area note".into()));
    assert_eq!(
        area.children[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(2.0)),
        }))
    );

    // The page break itself is dropped; what follows is still on page 3 of the
    // A4 landscape body, shifted by the 13.5 pt custom margins.
    assert_eq!(ws.region_page(regions[40].id), Some(2));
    assert!((regions[40].pos.y - 76.948).abs() < 0.01);

    // Picture with embedded PNG, converted display dimensions.
    let RegionKind::Image(image) = &regions[40].kind else {
        panic!("expected image, got {:?}", regions[40].kind);
    };
    assert_eq!(
        image.source,
        ImageSource::Embedded {
            format: ImageFormat::Png,
            base64: PNG_1X1_B64.to_string(),
        }
    );
    assert!((image.display_width - 72.0).abs() < 0.01);
    assert!((image.display_height - 36.0).abs() < 0.01);
    assert!(image.preserve_aspect_ratio);

    // Spec table.
    let RegionKind::Table(table) = &regions[41].kind else {
        panic!("expected table, got {:?}", regions[41].kind);
    };
    assert_eq!(table.columns[0].name, "v");
    assert_eq!(table.columns[1].name, "w");
    assert_eq!(
        table.rows,
        vec![vec![1.0, 4.0], vec![2.0, 5.0], vec![3.0, 6.0]]
    );

    // Solve block roles.
    let RegionKind::SolveBlock(block) = &regions[42].kind else {
        panic!("expected solve block, got {:?}", regions[42].kind);
    };
    assert_eq!(block.children.len(), 3);
    assert_eq!(block.children[0].role, SolveBlockRole::Guess);
    assert_eq!(block.children[1].role, SolveBlockRole::Constraint);
    assert_eq!(block.children[2].role, SolveBlockRole::Solver);
    assert!(matches!(
        &block.children[2].region.kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call { name, .. })) if name == "find"
    ));

    // 3D plot maps natively with its data trace and orthographic camera.
    let plot3d = regions
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Plot(plot) if plot.kind() == mathcrab_plot::PlotKind::Plot3D => Some(plot),
            _ => None,
        })
        .expect("3D plot region");
    assert_eq!(plot3d.plot.traces.len(), 1);
    assert_eq!(plot3d.plot.traces[0].data_expr.as_deref(), Some("(x * y)"));
    assert_eq!(
        plot3d.plot.plot3d.as_ref().expect("plot3d spec").projection,
        mathcrab_plot::Projection::Orthographic
    );

    // Reference include sanitized to a safe relative .mcrab path and disabled.
    let include_region = regions
        .iter()
        .find(|region| matches!(region.kind, RegionKind::Include(_)))
        .expect("include region");
    let RegionKind::Include(include) = &include_region.kind else {
        unreachable!();
    };
    assert_eq!(include.path, "lib/helper.mcrab");
    assert!(include_region.disable_calc);
    assert_eq!(round_trip(ws), *ws);
}

fn round_trip(worksheet: &mathcrab_document::Worksheet) -> mathcrab_document::Worksheet {
    let canonical = to_mcrab_string(worksheet).expect("serialize imported worksheet to mcrab");
    let restored = from_mcrab_str(&canonical).expect("reload canonical mcrab");
    assert_eq!(to_mcrab_string(&restored).unwrap(), canonical);
    restored
}

#[test]
fn imported_math_expressions_evaluate_through_the_core_environment() {
    let archive = full_fixture();
    let ws = read_mcdx_bytes(&archive).expect("import");
    let mut env = Environment::new();
    let mut values = Vec::new();
    for item in ws.evaluation_order_math() {
        if matches!(item.statement(), Statement::SymbolicEval { .. }) {
            continue;
        }
        if let Ok(value) = env.exec(item.statement()) {
            values.push(value);
        }
    }
    // Define x = 3, y = 4, integral = 9, derivative d²/dx² x³ at x=3 = 18,
    // partial ∂(x y²)/∂y at y=4 = 24, sum = 10, product = 120,
    // gradient = [6, 8], g_const = 7, program result = 25, matrix det = -2.
    let numbers: Vec<f64> = values
        .iter()
        .filter_map(|value| match value {
            Value::Number(Number::Real(value)) => Some(*value),
            _ => None,
        })
        .collect();
    for expected in [
        3.0, 4.0, 9.0, 18.0, 24.0, 10.0, 120.0, 7.0, 25.0, 120.0, 0.5, -2.0,
    ] {
        assert!(
            numbers.iter().any(|value| (value - expected).abs() < 1e-9),
            "expected evaluated value {expected}, got {numbers:?}"
        );
    }
}

#[test]
fn focused_math50_constructs_import() {
    // Integral algorithm child and attr selection.
    let stmt = parse_math(
        r#"<ml:apply><ml:integral algorithm="adaptive" auto-algorithm="false"/>
            <ml:lambda><ml:boundVars><ml:id>t</ml:id></ml:boundVars><ml:id>t</ml:id></ml:lambda>
            <ml:lowerBound><ml:real>0</ml:real></ml:lowerBound>
            <ml:upperBound><ml:real>1</ml:real></ml:upperBound>
            <ml:algorithm>adaptive</ml:algorithm></ml:apply>"#,
    );
    assert!(matches!(
        stmt,
        Statement::Evaluate(Expr::Integral {
            algorithm: IntegralAlgorithm::Adaptive,
            ..
        })
    ));

    // Range-based summation (no lowerBound).
    let stmt = parse_math(
        r#"<ml:apply><ml:summation/>
            <ml:lambda><ml:boundVars><ml:id>k</ml:id></ml:boundVars><ml:id>k</ml:id></ml:lambda>
            <ml:upperBound><ml:range><ml:real>1</ml:real><ml:real>5</ml:real></ml:range></ml:upperBound>
            </ml:apply>"#,
    );
    assert_eq!(
        stmt,
        Statement::Evaluate(Expr::Summation {
            var: "k".into(),
            bounds: IterationBounds::Range(Box::new(Expr::Range {
                start: Box::new(Expr::Number(1.0)),
                next: None,
                end: Box::new(Expr::Number(5.0)),
            })),
            body: Box::new(Expr::Ident("k".into())),
        })
    );

    // Local assignment in a program and both if branch kinds.
    let stmt = parse_math(
        r#"<ml:program>
          <ml:localDefine><ml:id>a</ml:id><ml:real>2</ml:real></ml:localDefine>
          <ml:if>
            <ml:test><ml:apply><ml:lessThan/><ml:id>a</ml:id><ml:real>3</ml:real></ml:apply></ml:test>
            <ml:then><ml:program><ml:break/></ml:program></ml:then>
            <ml:elseif>
              <ml:test><ml:apply><ml:equal/><ml:id>a</ml:id><ml:real>0</ml:real></ml:apply></ml:test>
              <ml:then><ml:program><ml:continue/></ml:program></ml:then>
            </ml:elseif>
            <ml:else><ml:program><ml:return><ml:real>0</ml:real></ml:return></ml:program></ml:else>
          </ml:if>
        </ml:program>"#,
    );
    let Statement::Evaluate(Expr::Program(steps)) = stmt else {
        panic!("expected program");
    };
    assert!(matches!(steps[0], ProgramStep::LocalAssign { .. }));
    let ProgramStep::If { else_body, .. } = &steps[1] else {
        panic!("expected if");
    };
    assert!(else_body.is_some());

    // Percent legacy encoding through `<mult>` with an id "%".
    let stmt =
        parse_math(r#"<ml:apply><ml:mult/><ml:id>%</ml:id><ml:real>25</ml:real></ml:apply>"#);
    assert_eq!(
        stmt,
        Statement::Evaluate(Expr::Call {
            name: "percent".into(),
            args: vec![Expr::Number(25.0)],
        })
    );

    // Element-of legacy infix id encoding.
    let stmt = parse_math(
        r#"<ml:apply fixity="infix"><ml:id>∈</ml:id><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply>"#,
    );
    assert!(matches!(
        stmt,
        Statement::Evaluate(Expr::Call { name, .. }) if name == "element_of"
    ));

    // Mixed number literal.
    let stmt = parse_math(
        r#"<ml:mixed><ml:whole><ml:real>2</ml:real></ml:whole><ml:numerator><ml:real>1</ml:real></ml:numerator><ml:denominator><ml:real>2</ml:real></ml:denominator></ml:mixed>"#,
    );
    assert_eq!(
        stmt,
        Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Number(2.0)),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            }),
        })
    );

    // Evaluation of a simple program with condition/loop flow.
    let stmt = parse_math(
        r#"<ml:program>
          <ml:localDefine><ml:id>s</ml:id><ml:real>0</ml:real></ml:localDefine>
          <ml:for><ml:id>i</ml:id><ml:range><ml:real>1</ml:real><ml:real>3</ml:real></ml:range>
            <ml:program><ml:localDefine><ml:id>s</ml:id><ml:apply><ml:plus/><ml:id>s</ml:id><ml:id>i</ml:id></ml:apply></ml:localDefine></ml:program>
          </ml:for>
          <ml:return><ml:id>s</ml:id></ml:return>
        </ml:program>"#,
    );
    assert_eq!(eval_expr(stmt), Value::Number(Number::Real(6.0)));
}

#[test]
fn structured_warnings_keep_supported_regions_and_mcrab_round_trip_is_canonical() {
    let regions = r#"
    <region region-id="1" top="10" left="0"><math><ml:eval><ml:real>5</ml:real></ml:eval></math></region>
    <region region-id="2" top="20" left="0"><excelComponent resultRef="1"><regions/></excelComponent></region>
    <region region-id="3" top="30" left="0"><chartComponent resultRef="2"><regions/></chartComponent></region>
    <region region-id="4" top="40" left="0"><oleObject item-idref="rId1" AutoResize="true"/></region>
    <region region-id="5" top="50" left="0"><oldAnimation href="a.gif" is-in-shadow="false" trackbar-height="1" orig-width="1" orig-height="1"/></region>
    <region region-id="6" top="60" left="0"><ProtectedItem data-idref="rId2" item-type="Area"/></region>
    <region region-id="7" top="70" left="0"><math><ml:apply><ml:plus/><ml:SliderScriptableControl Count="1"/><ml:real>1</ml:real></ml:apply></math></region>
    <region region-id="8" top="80" left="0"><reference href="../escape.mcdx" last-saved-date="x"/></region>
    <region region-id="9" top="90" left="0"><picture><gif item-idref="rId3"/></picture></region>
    <region region-id="10" top="100" left="0"><spec-table><math><ml:define><ml:id>x</ml:id><ml:real>1</ml:real></ml:define></math></spec-table></region>
    "#;
    let worksheet = worksheet_xml(regions);
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", worksheet.into_bytes()),
    ]);
    let report = read_mcdx_bytes_with_report(&archive).unwrap();
    assert_eq!(report.worksheet.regions().len(), 1);
    assert_eq!(report.warnings.len(), 9, "warnings: {:?}", report.warnings);
    for element in [
        "excelComponent",
        "chartComponent",
        "oleObject",
        "oldAnimation",
        "ProtectedItem",
        "SliderScriptableControl",
        "reference",
        "picture",
        "spec-table",
    ] {
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.element == element),
            "missing warning for {element}: {:?}",
            report.warnings
        );
    }
    assert!(
        report
            .warnings
            .iter()
            .all(|warning| warning.region_id.is_some())
    );
    let canonical = to_mcrab_string(&report.worksheet).unwrap();
    assert_eq!(from_mcrab_str(&canonical).unwrap(), report.worksheet);
}

#[test]
fn rich_text_inline_math_and_style_variants_import() {
    let xml = worksheet_xml(
        r##"
        <region region-id="1" top="10" left="0" width="300" height="80">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph>
                <Run>Value = </Run>
                <Run FontWeight="Bold" FontFamily="Consolas" FontSize="11" Foreground="#0f0" Background="#FFFF00">bold</Run>
                <Run TextDecorations="Underline Strikethrough">decor</Run>
              </Paragraph>
            </FlowDocument>
            <regions>
              <region region-id="101" text-caret-position="8">
                <math><ml:eval><ml:real>10</ml:real></ml:eval></math>
              </region>
            </regions>
          </text>
        </region>
        "##,
    );
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    let ws = read_mcdx_bytes(&archive).unwrap();
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text, got {:?}", ws.regions()[0].kind);
    };
    let paragraph = &document.paragraphs[0];
    assert!(
        paragraph
            .inlines
            .iter()
            .any(|inline| matches!(inline, InlineNode::EmbeddedMath { statement, .. } if statement == &Statement::Evaluate(Expr::Number(10.0))))
    );
    let mut saw_bold = false;
    let mut saw_decor = false;
    for inline in &paragraph.inlines {
        if let InlineNode::Run { text, style } = inline {
            if text == "bold" {
                saw_bold = true;
                assert!(style.bold);
                assert_eq!(style.font_family.as_deref(), Some("Consolas"));
                assert_eq!(style.font_size, Some(8.25));
                assert_eq!(style.color.as_deref(), Some("#0f0"));
                assert_eq!(style.highlight.as_deref(), Some("#FFFF00"));
            }
            if text == "decor" {
                saw_decor = true;
                assert!(style.underline);
                assert!(style.strikethrough);
            }
        }
    }
    assert!(saw_bold && saw_decor);
    // Canonical round-trip with embedded math id allocator.
    let canonical = to_mcrab_string(&ws).unwrap();
    let reloaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(reloaded, ws);
}

#[test]
fn plain_text_remains_plain_and_unknown_controls_warn_without_abort() {
    let xml = worksheet_xml(
        r#"
        <region top="10" left="10"><text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Alpha</Run> <Run>Beta</Run></Paragraph></FlowDocument></text></region>
        <region top="20" left="10"><math><ml:eval><ml:real>2</ml:real></ml:eval></math></region>
        <region top="30" left="10"><TextBoxScriptableControl Script="x"/></region>
        "#,
    );
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    let report = read_mcdx_bytes_with_report(&archive).unwrap();
    assert_eq!(report.worksheet.regions().len(), 2);
    assert_eq!(
        report.worksheet.regions()[0].kind,
        RegionKind::Text("Alpha Beta".into())
    );
    // TextBoxScriptableControl is not valid region content; it becomes a
    // warning rather than aborting the file.
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].element == "TextBoxScriptableControl");

    // A sibling with a scriptable control inside math is skipped with a
    // structured warning while keeping the rest of the worksheet.
    let xml = worksheet_xml(
        r#"
        <region top="10" left="10"><math><ml:apply><ml:plus/><ml:CheckBoxScriptableControl/><ml:real>2</ml:real></ml:apply></math></region>
        <region top="20" left="10"><math><ml:real>9</ml:real></math></region>
        "#,
    );
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    let report = read_mcdx_bytes_with_report(&archive).unwrap();
    assert_eq!(report.worksheet.regions().len(), 1);
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].element, "CheckBoxScriptableControl");
    assert_eq!(
        report.worksheet.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(9.0)))
    );
}

#[test]
fn symbolic_eval_and_program_ast_serialize_round_trip() {
    let mut ws = mathcrab_document::Worksheet::new("ast");
    ws.add(
        mathcrab_document::Position::default(),
        RegionKind::Math(Statement::GlobalDefine {
            name: "g".into(),
            expr: Expr::Number(3.0),
        }),
    );
    ws.add(
        mathcrab_document::Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::SymbolicEval {
            expr: Expr::Ident("x".into()),
            keywords: vec![SymbolicKeyword {
                name: "assume".into(),
                arguments: vec![Expr::Compare {
                    op: CompareOp::Eq,
                    lhs: Box::new(Expr::Ident("x".into())),
                    rhs: Box::new(Expr::Number(1.0)),
                }],
            }],
            hide_lhs: true,
            hide_keywords: true,
        }),
    );
    let program = Statement::Evaluate(Expr::Program(vec![
        ProgramStep::LocalAssign {
            target: Expr::Ident("s".into()),
            expr: Expr::Number(0.0),
        },
        ProgramStep::If {
            condition: Expr::Logical {
                op: LogicalOp::And,
                lhs: Box::new(Expr::Bool(true)),
                rhs: Box::new(Expr::Bool(true)),
            },
            then_body: vec![ProgramStep::Return(Expr::Number(1.0))],
            branches: vec![mathcrab_core::ConditionalBranch::also_if(
                Expr::Bool(false),
                vec![ProgramStep::Break],
            )],
            else_body: Some(vec![ProgramStep::Continue]),
        },
        ProgramStep::For {
            var: "i".into(),
            iterable: Expr::Range {
                start: Box::new(Expr::Number(1.0)),
                next: None,
                end: Box::new(Expr::Number(3.0)),
            },
            body: vec![ProgramStep::Expr(Expr::Ident("i".into()))],
        },
        ProgramStep::While {
            condition: Expr::Bool(false),
            body: vec![ProgramStep::Break],
        },
        ProgramStep::Try {
            body: vec![ProgramStep::Expr(Expr::Number(1.0))],
            on_error: vec![ProgramStep::Expr(Expr::Number(2.0))],
        },
        ProgramStep::Expr(Expr::Integral {
            var: "t".into(),
            lower: Box::new(Expr::Number(0.0)),
            upper: Box::new(Expr::Number(1.0)),
            body: Box::new(Expr::Ident("t".into())),
            algorithm: IntegralAlgorithm::Romberg,
        }),
        ProgramStep::Expr(Expr::Limit {
            var: "t".into(),
            target: Box::new(Expr::Ident("∞".into())),
            direction: LimitDirection::Left,
            body: Box::new(Expr::Ident("t".into())),
        }),
        ProgramStep::Expr(Expr::Gradient {
            vars: vec!["x".into()],
            body: Box::new(Expr::Ident("x".into())),
        }),
        ProgramStep::Expr(Expr::Product {
            var: "k".into(),
            bounds: IterationBounds::Range(Box::new(Expr::Ident("r".into()))),
            body: Box::new(Expr::Ident("k".into())),
        }),
    ]));
    ws.add(
        mathcrab_document::Position { x: 0.0, y: 40.0 },
        RegionKind::Math(program),
    );
    let canonical = to_mcrab_string(&ws).expect("serialize calculus/program AST");
    let reloaded = from_mcrab_str(&canonical).expect("reload calculus/program AST");
    assert_eq!(reloaded, ws);
    assert_eq!(to_mcrab_string(&reloaded).unwrap(), canonical);
}

#[test]
fn real_style_field_text_templates_ignore_rendered_cache() {
    let worksheet = worksheet_xml("");
    let header = r#"<?xml version="1.0" encoding="UTF-8"?>
<header xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="1" top="0" left="0">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Page 1 of 1</Run></Paragraph></FlowDocument></text>
        <pageNumber template="Page_@PageNo_of_@PagesTotal"/>
      </fieldText>
    </region>
    <region region-id="2" top="0" left="200">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Company Standard Definitions.mctx</Run></Paragraph></FlowDocument></text>
        <fileName/>
      </fieldText>
    </region>
  </regions>
</header>"#;
    let footer = r#"<?xml version="1.0" encoding="UTF-8"?>
<footer xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="3" top="0" left="0">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>05/07/2019</Run></Paragraph></FlowDocument></text>
        <dateSaved template="mm_dd_yyyy"/>
      </fieldText>
    </region>
    <region region-id="4" top="0" left="200">
      <fieldText>
        <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>1</Run></Paragraph></FlowDocument></text>
        <pageNumber template="(@PageNo)"/>
      </fieldText>
    </region>
  </regions>
</footer>"#;
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", worksheet.into_bytes()),
        ("mathcad/header.xml", header.as_bytes().to_vec()),
        ("mathcad/footer.xml", footer.as_bytes().to_vec()),
    ]);
    let report = read_mcdx_bytes_with_report(&archive).expect("import header/footer");
    let field = |field| HeaderFooterRunContent::Field(field);
    let text = |text: &str| HeaderFooterRunContent::Text(text.into());
    assert_eq!(
        contents(&report.worksheet.header_footer.header),
        vec![
            joined(vec![
                text("Page "),
                field(HeaderFooterField::PageNumber),
                text(" of "),
                field(HeaderFooterField::TotalPages),
            ]),
            HeaderFooterContent::Field(HeaderFooterField::FileName),
        ]
    );
    assert_eq!(
        contents(&report.worksheet.header_footer.footer),
        vec![
            HeaderFooterContent::Field(HeaderFooterField::SavedDate),
            joined(vec![
                text("("),
                field(HeaderFooterField::PageNumber),
                text(")"),
            ]),
        ]
    );
    // US paper: Prime's header body starts 0.25 in × 0.125 in inside the band.
    let placed = [(18.0, 9.0), (168.0, 9.0)];
    assert_placed_at(&report.worksheet.header_footer.header, &placed);
    assert_placed_at(&report.worksheet.header_footer.footer, &placed);
    assert!(
        report.warnings.is_empty(),
        "warnings: {:?}",
        report.warnings
    );
}

#[test]
fn real_style_placeholder_runs_map_wpf_symbol_carets() {
    let xml = worksheet_xml(
        r#"
        <region region-id="1" top="10" left="10" width="320" height="90">
          <text>
            <Section xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <List MarkerStyle="Decimal">
                <ListItem>
                  <Paragraph><Run>Value is </Run><Run> </Run></Paragraph>
                </ListItem>
                <ListItem>
                  <Paragraph><Run>Next is </Run><Run> </Run></Paragraph>
                </ListItem>
              </List>
            </Section>
            <regions>
              <region region-id="501" text-caret-position="14">
                <math><ml:real>1</ml:real></math>
              </region>
              <region region-id="502" text-caret-position="31">
                <math><ml:real>2</ml:real></math>
              </region>
            </regions>
          </text>
        </region>
        "#,
    );
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    let ws = read_mcdx_bytes(&archive).unwrap();
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text, got {:?}", ws.regions()[0].kind);
    };
    assert_eq!(document.paragraphs.len(), 2);
    for (paragraph, (text, value)) in document
        .paragraphs
        .iter()
        .zip([("Value is ", 1.0), ("Next is ", 2.0)])
    {
        assert_eq!(paragraph.plain_text(), text);
        assert!(
            matches!(
                paragraph.inlines.last(),
                Some(InlineNode::EmbeddedMath {
                    statement: Statement::Evaluate(Expr::Number(number)),
                    ..
                }) if *number == value
            ),
            "inlines: {:?}",
            paragraph.inlines
        );
    }
    let canonical = to_mcrab_string(&ws).expect("serialize rich text");
    assert_eq!(from_mcrab_str(&canonical).unwrap(), ws);
}

#[test]
fn xaml_package_placeholder_runs_and_font_inheritance_import() {
    let package = xaml_package(
        r##"<Section xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" FontFamily="Segoe UI" FontSize="14.6666666666667" Foreground="#FF112233"><Paragraph><Run>Root </Run><Run FontSize="16">Big </Run><Run> </Run></Paragraph></Section>"##,
    );
    // Section/LI/Paragraph/Run open tags + prefix text ("Root " 5 + "Big " 4)
    // => 4 structural open tags + 9 chars = 13; the placeholder space follows
    // the two text runs, so its caret offset is the sum of 4 open tags,
    // 2 Run closes/opens? Compute using the same WPF symbol model:
    // Section(1)+Paragraph(1)+Run1(1)+Root (5)+Run1 close(1)+Run2 open(1)+Big (4)+Run2 close(1)+Run3 open(1)=16.
    let xml = r#"
        <region region-id="1" top="10" left="10" width="320" height="80">
          <text item-idref="rIdFlow1">
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>
            <regions>
              <region region-id="501" text-caret-position="16">
                <math><ml:eval><ml:real>7</ml:real></ml:eval></math>
              </region>
            </regions>
          </text>
        </region>
        "#;
    let worksheet = worksheet_xml(xml);
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="{RELS_NS}"><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/flowDocument" Target="/mathcad/xaml/FlowDocument0.XamlPackage" Id="rIdFlow1" /></Relationships>"#
    );
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", worksheet.into_bytes()),
        ("mathcad/_rels/worksheet.xml.rels", rels.into_bytes()),
        ("mathcad/xaml/FlowDocument0.XamlPackage", package),
    ]);
    let ws = read_mcdx_bytes(&archive).expect("import xaml package with placeholder");
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text, got {:?}", ws.regions()[0].kind);
    };
    let paragraph = &document.paragraphs[0];
    assert_eq!(paragraph.plain_text(), "Root Big ");
    assert!(
        matches!(
            paragraph.inlines.last(),
            Some(InlineNode::EmbeddedMath {
                statement: Statement::Evaluate(Expr::Number(7.0)),
                ..
            })
        ),
        "inlines: {:?}",
        paragraph.inlines
    );
    let root_style = paragraph
        .inlines
        .iter()
        .find_map(|inline| match inline {
            InlineNode::Run { text, style } if text == "Root " => Some(style.clone()),
            _ => None,
        })
        .expect("root run");
    assert_eq!(root_style.font_family.as_deref(), Some("Segoe UI"));
    assert_eq!(root_style.font_size, Some(11.0));
    assert_eq!(root_style.color.as_deref(), Some("#FF112233"));
    let big_style = paragraph
        .inlines
        .iter()
        .find_map(|inline| match inline {
            InlineNode::Run { text, style } if text == "Big " => Some(style.clone()),
            _ => None,
        })
        .expect("big run");
    assert_eq!(big_style.font_size, Some(12.0));
    assert_eq!(big_style.font_family.as_deref(), Some("Segoe UI"));
}

#[test]
fn margin_types_paginate_continuous_top_and_shift_body_coordinates() {
    let worksheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50" xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>
    <region region-id="0" top="15" left="16"><math><ml:real>1</ml:real></math></region>
    <region region-id="1" top="864" left="96"><math><ml:real>2</ml:real></math></region>
  </regions>
</worksheet>"#;
    let presentation = r#"<?xml version="1.0" encoding="utf-8"?>
<presentation xmlns:ws="http://schemas.mathsoft.com/worksheet50" xmlns="http://schemas.ptc.com/mathcad/settings/presentation10">
  <pageModel paper-code="Letter" grid-size="Standard" orientation="Portrait" margin-type="Standard"/>
</presentation>"#;
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", worksheet.as_bytes().to_vec()),
        (
            "mathcad/settings/presentation.xml",
            presentation.as_bytes().to_vec(),
        ),
    ]);
    let ws = read_mcdx_bytes(&archive).expect("import margins and pages");
    assert_eq!(ws.pages.len(), 2);
    assert_eq!(
        ws.page_margins,
        Some(mathcrab_document::PageMargins::uniform(72.0))
    );
    // 15*0.75 + 72 = 83.25; 16*0.75 + 72 = 84.
    assert_eq!(
        ws.regions()[0].pos,
        mathcrab_document::Position { x: 84.0, y: 83.25 }
    );
    assert_eq!(ws.region_page(ws.regions()[0].id), Some(0));
    // 864 DIP == 648 pt == Letter body height; second region starts page 2.
    assert_eq!(
        ws.regions()[1].pos,
        mathcrab_document::Position { x: 144.0, y: 72.0 }
    );
    assert_eq!(ws.region_page(ws.regions()[1].id), Some(1));

    // "Default" is accepted as Standard for compatibility with older exports.
    let default_presentation = presentation.replace("Standard", "Default");
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", worksheet.as_bytes().to_vec()),
        (
            "mathcad/settings/presentation.xml",
            default_presentation.into_bytes(),
        ),
    ]);
    let ws = read_mcdx_bytes(&archive).expect("import default margin type");
    assert_eq!(
        ws.page_margins,
        Some(mathcrab_document::PageMargins::uniform(72.0))
    );
}

#[test]
fn compound_unit_names_import_and_serialize_without_warnings_or_errors() {
    let xml = worksheet_xml(
        r#"
        <region region-id="0" top="0" left="0">
          <math>
            <ml:globalDefine>
              <ml:id labels="UNIT">km/h</ml:id>
              <ml:apply><ml:div/><ml:id>km</ml:id><ml:id>hr</ml:id></ml:apply>
            </ml:globalDefine>
          </math>
        </region>
        <region region-id="1" top="10" left="0">
          <math>
            <ml:define>
              <ml:id>T</ml:id>
              <ml:apply><ml:scale/><ml:real>243</ml:real><ml:id labels="UNIT">ft·lbf</ml:id></ml:apply>
            </ml:define>
          </math>
        </region>
        <region region-id="2" top="20" left="0">
          <math><ml:eval><ml:id>T</ml:id></ml:eval></math>
        </region>
        "#,
    );
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    let report = read_mcdx_bytes_with_report(&archive).expect("import compound unit names");
    match &report.worksheet.regions()[0].kind {
        RegionKind::Math(Statement::GlobalDefine { name, expr }) => {
            assert_eq!(name, "km_per_h");
            assert!(matches!(expr, Expr::Binary { op: BinOp::Div, .. }));
        }
        other => panic!("expected global define, got {other:?}"),
    }
    let canonical = to_mcrab_string(&report.worksheet).expect("serialize compound unit names");
    let reloaded = from_mcrab_str(&canonical).expect("reload compound unit names");
    assert_eq!(reloaded, report.worksheet);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == McdxWarningKind::Approximated)
    );
}

#[test]
fn prime_marks_in_names_import_evaluate_and_round_trip() {
    let regions = [
        math_region(
            0.0,
            "<ml:define><ml:id>f'</ml:id><ml:real>2</ml:real></ml:define>",
        ),
        math_region(10.0, "<ml:eval><ml:id>f'</ml:id></ml:eval>"),
    ]
    .concat();
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        (
            "mathcad/worksheet.xml",
            worksheet_xml(&regions).into_bytes(),
        ),
    ]);
    let report = read_mcdx_bytes_with_report(&archive).expect("import prime names");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(matches!(
        &report.worksheet.regions()[0].kind,
        RegionKind::Math(Statement::Define { name, .. }) if name == "f'"
    ));
    let saved = to_mcrab_string(&report.worksheet).expect("save");
    let reloaded = from_mcrab_str(&saved).expect("reload");
    assert_eq!(reloaded, report.worksheet);

    let mut env = Environment::new();
    for (source, expected) in [
        ("f' := 2", None),
        ("f' =", Some(2.0)),
        ("g'(x') := x'^2", None),
        ("g'(3) =", Some(9.0)),
        ("h'' := g'(f') + 1", None),
        ("h'' =", Some(5.0)),
    ] {
        let statement = mathcrab_parser::parse_statement(source).expect(source);
        let value = env.exec(&statement).expect(source);
        if let Some(expected) = expected {
            assert_eq!(value, Value::Number(Number::Real(expected)), "{source}");
        }
    }
}

#[test]
fn plot_types_symbols_lines_and_axis_numbers_import() {
    use mathcrab_plot::{LineStyle, SymbolKind, TickFormat, TraceStyle};
    let expected = [
        ("lines", TraceStyle::Lines),
        ("columns", TraceStyle::Column),
        ("bars", TraceStyle::Bar),
        ("stems", TraceStyle::Stem),
        ("waterfall", TraceStyle::Waterfall),
        ("errors", TraceStyle::Error),
        ("boxes", TraceStyle::Box),
        ("effects", TraceStyle::Effects),
    ];
    let symbols = [
        ("none", SymbolKind::None),
        ("x", SymbolKind::Cross),
        ("plus", SymbolKind::Plus),
        ("point", SymbolKind::Circle),
        ("circle", SymbolKind::HollowCircle),
        ("star", SymbolKind::HollowStar),
        ("filledStar", SymbolKind::Star),
        ("filledRhombus", SymbolKind::Diamond),
    ];
    let lines = [
        ("None", LineStyle::None),
        ("Solid", LineStyle::Solid),
        ("Dash", LineStyle::Dashed),
        ("Dot", LineStyle::Dotted),
        ("DashDot", LineStyle::DashDot),
        ("DashDotDot", LineStyle::DashDotDot),
        ("Solid", LineStyle::Solid),
        ("Solid", LineStyle::Solid),
    ];
    let equations = "<plotEquation><math><ml:id>a</ml:id></math></plotEquation>".repeat(8);
    let traces: String = expected
        .iter()
        .zip(&symbols)
        .zip(&lines)
        .enumerate()
        .map(|(index, (((style, _), (symbol, _)), (line, _)))| {
            let points = if index == 0 { 40 } else { 500 };
            format!(
                r#"<trace num-of-points="{points}"><traceStyle symbol="{symbol}" line-style="{line}">{style}</traceStyle></trace>"#
            )
        })
        .collect();
    let xml = worksheet_xml(&format!(
        r#"<region region-id="0" top="0" left="0" width="300" height="200"><plot><xyPlot><axes>
        <xAxis rank="1"><axisGrid><gridLabels/><gridLines/><tickMarks/></axisGrid>
          <plotEquations>{equations}</plotEquations></xAxis>
        <yAxis rank="1"><axisGrid><gridLabels display="true"/><gridLines display="true"/><tickMarks display="true"/></axisGrid>
          <numberFormat><engineering precision="2" show-trailing-zeros="true"/></numberFormat>
          <plotEquations>{equations}</plotEquations></yAxis>
        </axes><traces>{traces}</traces></xyPlot></plot></region>"#
    ));
    let archive = build_zip(&[
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("mathcad/worksheet.xml", xml.into_bytes()),
    ]);
    let worksheet = read_mcdx_bytes(&archive).unwrap();
    let RegionKind::Plot(region) = &worksheet.regions()[0].kind else {
        panic!("expected a plot");
    };
    let plot = &region.plot;
    assert_eq!(plot.traces.len(), 8);
    for (index, trace) in plot.traces.iter().enumerate() {
        assert_eq!(trace.style, expected[index].1);
        assert_eq!(trace.symbol, symbols[index].1);
        assert_eq!(trace.line_style, lines[index].1);
        // 500 is what Mathcad saves when nobody chose a number.
        assert_eq!(trace.points, (index == 0).then_some(40));
    }
    // Mathcad leaves out what is hidden.
    let (x, y) = (&plot.x_axes[0], &plot.y_axes[0]);
    assert!(!plot.gridlines.x && plot.gridlines.y);
    assert!(!x.show_ticks && !x.show_tick_values);
    assert!(y.show_ticks && y.show_tick_values);
    assert_eq!(x.tick_format, TickFormat::Automatic);
    assert_eq!(
        (y.tick_format, y.tick_decimals),
        (TickFormat::Engineering, Some(2))
    );
    round_trip(&worksheet);
}
