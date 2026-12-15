use super::*;

fn strings(fields: &[&str]) -> Vec<String> {
    fields.iter().map(|text| (*text).to_owned()).collect()
}

/// UDL-DLG-3: the five comment fields pack as Notepad++'s files store them, an empty field as its
/// prefix alone, and unpack to the same fields.
#[test]
fn comment_fields_pack_and_unpack() {
    let fields = strings(&["// #", "", "", "/*", "*/"]);
    let list = pack(&fields);
    assert_eq!(list, "00// 00# 01 02 03/* 04*/");
    for (index, text) in fields.iter().enumerate() {
        assert_eq!(&field(&list, index), text, "field {index}");
    }
}

/// UDL-DLG-3: a `((` group keeps its spaces under one prefix, and the delimiters' prefixes run
/// past ten without a leading zero.
#[test]
fn groups_and_two_digit_prefixes() {
    let mut fields = vec![String::new(); DELIMITER_FIELDS];
    fields[0] = "((a b)) c".to_owned();
    fields[23] = "\"".to_owned();
    let list = pack(&fields);
    assert!(list.starts_with("00((a b)) 00c 01 02 03"), "{list}");
    assert!(list.ends_with(" 22 23\""), "{list}");
    assert_eq!(field(&list, 0), "((a b)) c");
    assert_eq!(field(&list, 23), "\"");
    assert_eq!(field(&list, 10), "");
}

/// UDL-DLG-3: the shipped Markdown UDL's lists read back through the fields and pack to the same
/// list.
#[test]
fn shipped_lists_round_trip_through_the_fields() {
    let bytes =
        include_bytes!("../../../tests/fixtures/userDefineLangs/markdown._preinstalled.udl.xml");
    let lang = crate::udl::read(bytes, 0)
        .expect("a UDL file")
        .langs
        .remove(0);
    for (list, count) in [(0, COMMENT_FIELDS), (27, DELIMITER_FIELDS)] {
        let fields: Vec<String> = (0..count)
            .map(|index| field(&lang.lists[list], index))
            .collect();
        assert_eq!(pack(&fields), lang.lists[list], "list {list}");
    }
}
