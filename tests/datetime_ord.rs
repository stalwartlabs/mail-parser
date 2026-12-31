use mail_parser::DateTime;
use std::{cmp::Ordering, collections::BTreeSet};

#[test]
fn ord_agrees_with_eq() {
    let utc = DateTime::parse_rfc3339("2024-01-01T10:00:00Z").unwrap();
    let cet = DateTime::parse_rfc3339("2024-01-01T11:00:00+01:00").unwrap();
    let later = DateTime::parse_rfc3339("2024-01-01T10:00:01Z").unwrap();

    assert_ne!(utc, cet);
    assert_ne!(utc.cmp(&cet), Ordering::Equal);
    assert!(utc < later && cet < later);
    assert_eq!(BTreeSet::from([utc, cet, later]).len(), 3);
}
