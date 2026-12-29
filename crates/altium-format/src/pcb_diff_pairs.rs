//! A board's differential pairs (`DifferentialPairs6/Data`, #107):
//! `[u32 len][params]` records as `Classes6/Data`, one per pair, naming the
//! pair and its two nets. Layout: `docs/FORMAT_NOTES.md`, "Differential
//! pairs".

use crate::error::Result;
use crate::params::Params;
use crate::pcb::text_records;

/// The `KIND` of a class whose members are differential pairs, by name.
pub const DIFF_PAIR_CLASS: i64 = 6;

/// One differential pair.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiffPair {
    /// `NAME` as stored.
    pub name: String,
    /// `POSITIVENETNAME`.
    pub positive: String,
    /// `NEGATIVENETNAME`.
    pub negative: String,
}

impl DiffPair {
    fn of(p: &Params) -> Self {
        DiffPair {
            name: p.string("NAME"),
            positive: p.string("POSITIVENETNAME"),
            negative: p.string("NEGATIVENETNAME"),
        }
    }
}

/// The board's differential pairs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiffPairs {
    pub pairs: Vec<DiffPair>,
    /// The stream does not read whole; no pair read before the fault is
    /// kept, so every pair fact is unknown.
    pub unread: bool,
    pub error: Option<String>,
}

/// The pairs of the `DifferentialPairs6/Data` stream `read`: none without
/// one.
pub fn diff_pairs_read(read: Result<Option<Vec<u8>>>) -> DiffPairs {
    match read.and_then(|data| text_records(data.as_deref(), "DifferentialPairs6")) {
        Ok(records) => DiffPairs {
            pairs: records.iter().map(DiffPair::of).collect(),
            ..Default::default()
        },
        Err(e) => DiffPairs {
            unread: true,
            error: Some(e.to_string()),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(text: &str) -> Vec<u8> {
        let mut out = (text.len() as u32 + 1).to_le_bytes().to_vec();
        out.extend(text.as_bytes());
        out.push(0);
        out
    }

    #[test]
    fn each_record_is_a_pair_with_its_two_nets() {
        let mut data = record("|NAME=USB1_D|POSITIVENETNAME=USB1_D_P|NEGATIVENETNAME=USB1_D_N|");
        data.extend(record(
            "|name=CP_D|positivenetname=CP_P|negativenetname=CP_N|",
        ));
        let read = diff_pairs_read(Ok(Some(data)));
        assert!(!read.unread);
        assert_eq!(
            read.pairs,
            [
                DiffPair {
                    name: "USB1_D".into(),
                    positive: "USB1_D_P".into(),
                    negative: "USB1_D_N".into(),
                },
                DiffPair {
                    name: "CP_D".into(),
                    positive: "CP_P".into(),
                    negative: "CP_N".into(),
                },
            ]
        );
    }

    #[test]
    fn no_stream_is_no_pairs_and_a_cut_stream_is_unread() {
        assert_eq!(diff_pairs_read(Ok(None)), DiffPairs::default());
        let cut = diff_pairs_read(Ok(Some(vec![0x40, 0, 0, 0, b'|'])));
        assert!(cut.unread && cut.pairs.is_empty());
    }
}
