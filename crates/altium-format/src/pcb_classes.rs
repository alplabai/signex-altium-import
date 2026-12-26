//! A board's object classes (`Classes6/Data`, #55): `[u32 len][params]`
//! records, one per class. Layout: `docs/FORMAT_NOTES.md`, "Classes".

use crate::error::Result;
use crate::params::Params;
use crate::pcb::text_records;

/// The kind code of a net class.
pub const NET_CLASS: i64 = 0;
/// The kind code of a component class.
pub const COMPONENT_CLASS: i64 = 1;
/// The kind code of a pad class.
pub const PAD_CLASS: i64 = 3;

/// One class.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Class {
    /// `NAME` as stored, not trimmed.
    pub name: String,
    /// `KIND`; 0 (a net class) when missing or not a number.
    pub kind: i64,
    /// `M0`, `M1`, … in order, up to the first index missing: object
    /// names (net names, designators, `<designator>-<pad>`).
    pub members: Vec<String>,
    /// A built-in class holding every object of its kind (`SUPERCLASS`
    /// is `TRUE`); it has no members.
    pub superclass: bool,
}

impl Class {
    fn of(p: &Params) -> Self {
        let members = (0..)
            .map_while(|i| p.get(&format!("M{i}")).map(str::to_string))
            .collect();
        Class {
            name: p.string("NAME"),
            kind: p.i64("KIND").unwrap_or(NET_CLASS),
            members,
            superclass: p.str("SUPERCLASS").trim().eq_ignore_ascii_case("TRUE"),
        }
    }
}

/// The board's classes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Classes {
    pub classes: Vec<Class>,
    /// The stream does not read whole; the classes read before the fault
    /// are not kept, so every class fact is unknown.
    pub unread: bool,
    pub error: Option<String>,
}

/// The classes of the `Classes6/Data` stream `read`: none without one.
pub fn classes_read(read: Result<Option<Vec<u8>>>) -> Classes {
    match read.and_then(|data| text_records(data.as_deref(), "Classes6")) {
        Ok(records) => Classes {
            classes: records.iter().map(Class::of).collect(),
            ..Default::default()
        },
        Err(e) => Classes {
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
    fn classes_read_their_kind_members_and_superclass_flag() {
        let mut data = record("|NAME=Power|KIND=0|M0=VCC|M1=GND|M3=SKIPPED|MEMBERCOUNT=9");
        data.extend(record("|NAME=All Nets|KIND=0|SUPERCLASS= true "));
        data.extend(record("|NAME= Odd |KIND=x|M0=U1"));
        let read = classes_read(Ok(Some(data)));
        assert!(!read.unread);
        let [power, all, odd] = read.classes.as_slice() else {
            panic!("three classes: {read:?}");
        };
        assert_eq!(power.kind, NET_CLASS);
        assert_eq!(power.members, ["VCC", "GND"]);
        assert!(!power.superclass);
        assert!(all.superclass && all.members.is_empty());
        // Not trimmed; a kind that does not read is a net class.
        assert_eq!((odd.name.as_str(), odd.kind), (" Odd ", NET_CLASS));
    }

    #[test]
    fn a_stream_that_does_not_read_marks_the_classes_unread() {
        let mut data = record("|NAME=Power|KIND=0");
        data.extend(50u32.to_le_bytes());
        let read = classes_read(Ok(Some(data)));
        assert!(read.unread && read.classes.is_empty());
        assert_eq!(classes_read(Ok(None)), Classes::default());
    }
}
