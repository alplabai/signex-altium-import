//! `<sheet>.Harness`: the harness types a sheet uses, one per line as
//! `TYPE=ENTRY1,ENTRY2,...`.

use std::io::Read;
use std::path::Path;

use crate::error::{Error, Result};

/// Larger files are refused: 4 MiB. Definitions are a few kilobytes.
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct HarnessDef {
    pub name: String,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct HarnessFile {
    pub definitions: Vec<HarnessDef>,
    /// Lines that are not blank and define nothing.
    pub unread: usize,
}

impl HarnessFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|source| Error::Io {
                path: path.to_path_buf(),
                source,
            })?;
        if bytes.len() as u64 > MAX_BYTES {
            let limit = MAX_BYTES / (1024 * 1024);
            return Err(Error::Malformed(format!("larger than {limit} MiB")));
        }
        Ok(Self::parse(&crate::prj::decode(&bytes)))
    }

    pub fn parse(text: &str) -> Self {
        let mut file = HarnessFile::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (name, entries) = line.split_once('=').unwrap_or(("", ""));
            if name.trim().is_empty() {
                file.unread += 1;
                continue;
            }
            file.definitions.push(HarnessDef {
                name: name.trim().to_string(),
                entries: entries
                    .split(',')
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
                    .map(str::to_string)
                    .collect(),
            });
        }
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_definition_per_line() {
        let f = HarnessFile::parse("BUS_A=CLK,DATA\r\nBUS_B= X , ,Y\r\n\r\nnot a line\r\n=Z\r\n");
        assert_eq!(f.definitions.len(), 2);
        assert_eq!(f.definitions[0].name, "BUS_A");
        assert_eq!(f.definitions[0].entries, ["CLK", "DATA"]);
        assert_eq!(f.definitions[1].entries, ["X", "Y"]);
        assert_eq!(f.unread, 2);
    }
}
