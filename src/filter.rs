//! Which files to look at: kind, file name, size.

use clap::ValueEnum;
use regex::bytes::{Regex, RegexBuilder};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Kind {
    Audio,
    Video,
    Image,
    Document,
    Archive,
}

impl Kind {
    fn exts(self) -> &'static str {
        match self {
            Kind::Audio => "mp3 m4a m4b aac flac wav aif aiff ogg oga opus wma alac ape amr mid midi caf dsf dff mka wv",
            Kind::Video => {
                "mp4 m4v mov avi mkv webm wmv flv mpg mpeg mpe m2v m2ts mts ts vob 3gp 3g2 ogv mxf divx asf rm rmvb insv"
            }
            Kind::Image => {
                "jpg jpeg jpe jfif png gif bmp tif tiff webp heic heif avif jxl svg ico psd xcf raw dng cr2 cr3 crw nef \
                 nrw arw srf sr2 orf rw2 raf pef srw x3f 3fr erf kdc mrw insp"
            }
            Kind::Document => {
                "pdf doc docx docm dot dotx xls xlsx xlsm ppt pptx pptm odt ods odp odg rtf txt md csv tsv epub mobi azw \
                 azw3 djvu pages numbers key tex xps"
            }
            Kind::Archive => "zip rar 7z tar gz tgz bz2 tbz2 xz txz zst lz4 lzma cab iso dmg img pkg deb rpm jar msi",
        }
    }
}

pub struct Filter {
    /// Lowercase endings without the dot; none means any file.
    exts: Option<HashSet<Vec<u8>>>,
    regex: Option<Regex>,
    min: u64,
    max: u64,
}

impl Filter {
    /// Kinds and endings add up (either may match); everything else must match too.
    pub fn new(kinds: &[Kind], exts: &[String], regex: Option<&str>, min: u64, max: u64) -> Result<Filter, String> {
        let mut set = HashSet::new();
        for k in kinds {
            set.extend(k.exts().split_whitespace().map(|e| e.as_bytes().to_vec()));
        }
        for e in exts {
            set.insert(e.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase().into_bytes());
        }
        let regex = match regex {
            Some(r) => Some(RegexBuilder::new(r).case_insensitive(true).build().map_err(|e| e.to_string())?),
            None => None,
        };
        let exts = if kinds.is_empty() && exts.is_empty() { None } else { Some(set) };
        Ok(Filter { exts, regex, min, max })
    }

    pub fn size(&self, n: u64) -> bool {
        n >= self.min && n <= self.max
    }

    pub fn name(&self, name: &[u8]) -> bool {
        if let Some(set) = &self.exts {
            let Some(dot) = name.iter().rposition(|&b| b == b'.') else { return false };
            if !set.contains(&name[dot + 1..].to_ascii_lowercase()) {
                return false;
            }
        }
        self.regex.as_ref().is_none_or(|r| r.is_match(name))
    }
}

/// "500", "16k", "10M", "1.5GB" (1 k = 1024 bytes).
pub fn parse_size(s: &str) -> Result<u64, String> {
    let t = s.trim().to_ascii_lowercase();
    let cut = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
    let n: f64 = t[..cut].parse().map_err(|_| format!("'{s}' is not a size; write it like 500k, 10M or 1.5G"))?;
    let shift = match t[cut..].trim() {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 10,
        "m" | "mb" | "mib" => 20,
        "g" | "gb" | "gib" => 30,
        "t" | "tb" | "tib" => 40,
        _ => return Err(format!("'{s}' is not a size; write it like 500k, 10M or 1.5G")),
    };
    Ok((n * (1u64 << shift) as f64) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("500"), Ok(500));
        assert_eq!(parse_size("16k"), Ok(16384));
        assert_eq!(parse_size("1.5 GB"), Ok(1610612736));
        assert!(parse_size("ten").is_err() && parse_size("5x").is_err());
    }

    #[test]
    fn names() {
        let f = Filter::new(&[Kind::Image], &["*.XYZ".into()], Some("^img_"), 1, 100).unwrap();
        assert!(f.name(b"IMG_1.JPG") && f.name(b"img_2.xyz"));
        assert!(!f.name(b"photo.jpg") && !f.name(b"img_3.mp3") && !f.name(b"img_jpg"));
        assert!(f.size(1) && f.size(100) && !f.size(0) && !f.size(101));
    }
}
