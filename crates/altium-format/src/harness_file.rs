//! `<sheet>.Harness`: the harness types a sheet uses, one per line as
//! `TYPE=ENTRY1,ENTRY2,...`.

use std::path::Path;

use crate::error::{Error, Result};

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
        let bytes = std::fs::read(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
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
