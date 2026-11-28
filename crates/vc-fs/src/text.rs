use std::io::{Read, Write};

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use sha2::{Digest, Sha256};
use vc_protocol::{LineEnding, RpcError};

pub fn decode(bytes: &[u8], requested: Option<&str>) -> Result<(String, String, bool), RpcError> {
    let bom = Encoding::for_bom(bytes);
    let explicit = requested.map(find_encoding).transpose()?;
    if explicit.is_none()
        && !matches!(bom, Some((encoding, _)) if encoding == UTF_16LE || encoding == UTF_16BE)
        && bytes.iter().take(8192).any(|&byte| byte == 0)
    {
        return Err(RpcError::binary_file("File contains binary data"));
    }
    let (encoding, skip) = if let Some(encoding) = explicit {
        (
            encoding,
            bom.filter(|(detected, _)| *detected == encoding)
                .map_or(0, |(_, size)| size),
        )
    } else if let Some(bom) = bom {
        bom
    } else if std::str::from_utf8(bytes).is_ok() {
        (UTF_8, 0)
    } else {
        let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
        detector.feed(bytes, true);
        (detector.guess(None, Utf8Detection::Deny), 0)
    };
    let (content, _) = encoding.decode_without_bom_handling(&bytes[skip..]);
    Ok((
        content.into_owned(),
        encoding.name().to_ascii_lowercase(),
        skip > 0,
    ))
}

fn find_encoding(label: &str) -> Result<&'static Encoding, RpcError> {
    Encoding::for_label_no_replacement(label.as_bytes())
        .ok_or_else(|| RpcError::unsupported(format!("Unknown encoding: {label}")))
}

pub fn encode(content: &str, label: &str, bom: bool) -> Result<Vec<u8>, RpcError> {
    let encoding = find_encoding(label)?;
    let prefix: &[u8] = match (bom, encoding) {
        (false, _) => &[],
        (true, encoding) if encoding == UTF_8 => &[0xef, 0xbb, 0xbf],
        (true, encoding) if encoding == UTF_16LE => &[0xff, 0xfe],
        (true, encoding) if encoding == UTF_16BE => &[0xfe, 0xff],
        _ => {
            return Err(RpcError::unsupported(format!(
                "{label} has no supported BOM"
            )));
        }
    };
    let mut bytes = prefix.to_vec();
    if encoding == UTF_16LE || encoding == UTF_16BE {
        for unit in content.encode_utf16() {
            let pair = if encoding == UTF_16LE {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
    } else {
        let (output, _, errors) = encoding.encode(content);
        if errors {
            return Err(RpcError::unsupported(format!(
                "Text cannot be represented in {label}"
            )));
        }
        bytes.extend_from_slice(&output);
    }
    Ok(bytes)
}

pub fn line_ending(content: &str) -> LineEnding {
    let mut lf = false;
    let mut crlf = false;
    let mut cr = false;
    let mut bytes = content.bytes().peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\r' if bytes.next_if_eq(&b'\n').is_some() => crlf = true,
            b'\r' => cr = true,
            b'\n' => lf = true,
            _ => {}
        }
    }
    match (lf, crlf, cr) {
        (true, false, false) => LineEnding::Lf,
        (false, true, false) => LineEnding::Crlf,
        (false, false, false) => LineEnding::None,
        _ => LineEnding::Mixed,
    }
}

pub fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn hash_reader(mut file: impl Read) -> Result<String, RpcError> {
    struct Sink(Sha256);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Sink(Sha256::new());
    std::io::copy(&mut file, &mut sink)?;
    Ok(hex::encode(sink.0.finalize()))
}
