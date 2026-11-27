//! `session.xml` (chapter `docs/spec/02-formats/session.md`): Notepad++ v8.9.9's reader
//! (`Parameters.cpp:3416-3755`) and writer (`Parameters.cpp:4830-4959`), saved by pugixml
//! (`NppXml.h:47-48`).
//!
//! No `session.xml` captured from Notepad++ exists in the repository. The expected bytes below are
//! written by hand from `writeSession`'s attribute order and pugixml's layout: the declaration
//! `createNewDeclaration` makes (`NppXml.h:221-225`) with no space before `?>`, a four-space
//! indent, ` />` for an empty element and CR LF line ends (`pugixml.cpp:4360-4451`, `:7906-7932`).

use std::time::{Duration, UNIX_EPOCH};

use npp_core::formats::FormatError;
use npp_core::formats::session::{
    BACKUP_SUFFIX, BeforeWrite, BrowserRoot, FAILED_SUFFIX, FileBrowser, FileEntry, FileTime,
    Session, SessionFile, Source, before_write, load,
};

/// LF text as the CR LF bytes pugixml's text mode writes.
fn crlf(text: &str) -> Vec<u8> {
    text.replace('\n', "\r\n").into_bytes()
}

fn parse(text: &str) -> SessionFile {
    SessionFile::parse(text.as_bytes()).expect("a session")
}

fn written(file: &SessionFile) -> String {
    String::from_utf8(file.to_bytes().expect("writes")).expect("UTF-8")
}

/// SES-01: two views with a clone of `a.cpp`, bookmarks, folds, a renamed untitled tab and the
/// File Browser, as another program might leave it: unknown attributes first, `filename` out of
/// order, two-space indent, a single-quoted declaration, LF line ends, and an unknown element
/// between `<Mark>` and `<Fold>`.
const SES_01_INPUT: &str = r#"<?xml version='1.0' encoding='UTF-8'?>
<NotepadPlus>
  <Session futureSessionAttribute="kept" activeView="1">
    <mainView activeIndex="1">
      <File filename="C:\src\a.cpp" futureFileAttribute="kept" firstVisibleLine="0" xOffset="24" scrollWidth="1" startPos="10" endPos="12" selMode="0" offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="no" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">
        <Mark line="12" />
        <Extra><Deep a="b" /></Extra>
        <Mark line="30" />
        <Fold line="3" />
      </File>
      <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="new 4" backupFilePath="C:\Users\u\AppData\Roaming\Notepad++\backup\new 4@2024-03-01_123456" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" untitleTabRenamed="yes" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">
        <Mark line="2" />
      </File>
    </mainView>
    <subView activeIndex="0">
      <File firstVisibleLine="4" xOffset="0" scrollWidth="1" startPos="40" endPos="41" selMode="2" offset="0" wrapCount="3" lang="C++" encoding="1252" userReadOnly="yes" filename="C:\src\a.cpp" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="2" RTL="yes" tabPinned="yes" mapFirstVisibleDisplayLine="7" mapFirstVisibleDocLine="7" mapLastVisibleDocLine="60" mapNbLine="54" mapHigherPos="900" mapWidth="120" mapHeight="480" mapKByteInDoc="64" mapWrapIndentMode="1" mapIsWrap="yes" />
    </subView>
    <FileBrowser latestSelectedItem="C:\src">
      <root foldername="C:\src"><expanded path="C:\src\lib" /></root>
    </FileBrowser>
  </Session>
</NotepadPlus>
"#;

/// What `writeSession` writes for SES-01, with the unknown attribute appended after the known ones
/// and the unknown element after `<Mark>` and `<Fold>`.
const SES_01_WRITTEN: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<NotepadPlus>
    <Session activeView="1" futureSessionAttribute="kept">
        <mainView activeIndex="1">
            <File firstVisibleLine="0" xOffset="24" scrollWidth="1" startPos="10" endPos="12" selMode="0" offset="0" wrapCount="0" lang="C++" encoding="-1" userReadOnly="no" filename="C:\src\a.cpp" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" futureFileAttribute="kept">
                <Mark line="12" />
                <Mark line="30" />
                <Fold line="3" />
                <Extra>
                    <Deep a="b" />
                </Extra>
            </File>
            <File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="Normal Text" encoding="-1" userReadOnly="no" filename="new 4" backupFilePath="C:\Users\u\AppData\Roaming\Notepad++\backup\new 4@2024-03-01_123456" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" untitleTabRenamed="yes" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no">
                <Mark line="2" />
            </File>
        </mainView>
        <subView activeIndex="0">
            <File firstVisibleLine="4" xOffset="0" scrollWidth="1" startPos="40" endPos="41" selMode="2" offset="0" wrapCount="3" lang="C++" encoding="1252" userReadOnly="yes" filename="C:\src\a.cpp" backupFilePath="" originalFileLastModifTimestamp="3721910272" originalFileLastModifTimestampHigh="31091668" tabColourId="2" RTL="yes" tabPinned="yes" mapFirstVisibleDisplayLine="7" mapFirstVisibleDocLine="7" mapLastVisibleDocLine="60" mapNbLine="54" mapHigherPos="900" mapWidth="120" mapHeight="480" mapKByteInDoc="64" mapWrapIndentMode="1" mapIsWrap="yes" />
        </subView>
        <FileBrowser latestSelectedItem="C:\src">
            <root foldername="C:\src">
                <expanded path="C:\src\lib" />
            </root>
        </FileBrowser>
    </Session>
</NotepadPlus>
"#;

#[test]
fn ses_01_round_trips_in_writer_order() {
    let file = parse(SES_01_INPUT);
    let session = &file.session;

    // The reader's fields, from the attribute text.
    assert_eq!(session.active_view, 1);
    assert_eq!(session.main_view.active_index, 1);
    assert_eq!(session.sub_view.active_index, 0);
    assert_eq!(session.main_view.files.len(), 2);
    assert_eq!(session.sub_view.files.len(), 1);
    let a = &session.main_view.files[0];
    assert_eq!(a.file_name, r"C:\src\a.cpp");
    assert_eq!(a.lang, "C++");
    assert_eq!(a.encoding, -1);
    assert_eq!(
        (
            a.position.x_offset,
            a.position.start_pos,
            a.position.end_pos
        ),
        (24, 10, 12)
    );
    assert_eq!(a.position.scroll_width, 1);
    assert_eq!(a.marks, [12, 30]);
    assert_eq!(a.folds, [3]);
    assert_eq!(
        a.original_modified,
        FileTime {
            low: 3_721_910_272,
            high: 31_091_668
        }
    );
    assert_eq!(a.map.kbyte_in_doc, 512);
    let untitled = &session.main_view.files[1];
    assert_eq!(untitled.file_name, "new 4");
    assert!(untitled.untitled_tab_renamed);
    assert_eq!(untitled.marks, [2]);
    // The payload path is kept as written; the payload loader confines it.
    assert_eq!(
        untitled.backup_file_path,
        r"C:\Users\u\AppData\Roaming\Notepad++\backup\new 4@2024-03-01_123456"
    );
    let clone = &session.sub_view.files[0];
    assert_eq!(clone.file_name, a.file_name);
    assert!(clone.user_read_only && clone.rtl && clone.pinned);
    assert_eq!((clone.encoding, clone.tab_colour), (1252, 2));
    assert_eq!((clone.position.sel_mode, clone.position.wrap_count), (2, 3));
    assert_eq!(
        (
            clone.map.first_visible_display_line,
            clone.map.higher_pos,
            clone.map.kbyte_in_doc,
            clone.map.wrap_indent_mode,
            clone.map.is_wrap
        ),
        (7, 900, 64, 1, true)
    );
    assert_eq!(
        session.file_browser,
        Some(FileBrowser {
            selected_item: r"C:\src".into(),
            roots: vec![BrowserRoot {
                folder: r"C:\src".into(),
                expanded: vec![r"C:\src\lib".into()],
                ..BrowserRoot::default()
            }],
        })
    );

    // Written in Notepad++'s order and layout, and a fixed point.
    assert_eq!(
        written(&file),
        String::from_utf8(crlf(SES_01_WRITTEN)).expect("present")
    );
    let again = SessionFile::parse(&file.to_bytes().expect("writes")).expect("parses");
    assert_eq!(again.session, file.session);
    assert_eq!(
        again.to_bytes().expect("writes"),
        file.to_bytes().expect("writes")
    );
}

/// `writeSession` on an empty `Session` (`Parameters.cpp:4863-4959`): both views, no File
/// Browser, and `userReadOnly` written as `isUserReadOnly && !isMonitoring` (`:4903`).
#[test]
fn ses_01_writes_notepads_skeleton_and_defaults() {
    assert_eq!(
        SessionFile::from(Session::default())
            .to_bytes()
            .expect("writes"),
        crlf(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<NotepadPlus>\n    <Session activeView=\"0\">\n        <mainView activeIndex=\"0\" />\n        <subView activeIndex=\"0\" />\n    </Session>\n</NotepadPlus>\n"
        )
    );
    let mut tail = FileEntry::new("/var/log/x.log");
    tail.user_read_only = true;
    tail.monitoring = true;
    let mut session = Session::default();
    session.main_view.files.push(tail);
    let text = written(&SessionFile::from(session));
    assert!(text.contains(
        r#"<File firstVisibleLine="0" xOffset="0" scrollWidth="1" startPos="0" endPos="0" selMode="0" offset="0" wrapCount="0" lang="" encoding="-1" userReadOnly="no" filename="/var/log/x.log" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="-1" RTL="no" tabPinned="no" mapFirstVisibleDisplayLine="-1" mapFirstVisibleDocLine="-1" mapLastVisibleDocLine="-1" mapNbLine="-1" mapHigherPos="-1" mapWidth="-1" mapHeight="-1" mapKByteInDoc="512" mapWrapIndentMode="-1" mapIsWrap="no" />"#
    ));
}

/// Reader defaults and conversions (`Parameters.cpp:3513-3655`): absent attributes take
/// `Position`'s and `MapPosition`'s defaults, booleans are `yes` only, integers are pugixml's,
/// and Mark or Fold lines of -1 or less are dropped.
#[test]
fn ses_01_reader_defaults_and_conversions() {
    let file = parse(
        r#"<NotepadPlus><Session activeView="-3"><mainView activeIndex="x">
        <File filename="f" RTL="YES" tabPinned="yes " userReadOnly="" encoding="0x4E4" tabColourId="7" startPos="  -5" mapKByteInDoc="">
          <Mark line="-1" /><Mark line="0" /><Mark /><Fold line="abc" /><Fold line="9223372036854775808" />
        </File><File lang="no name" /></mainView></Session></NotepadPlus>"#,
    );
    let session = &file.session;
    assert_eq!(session.active_view, 0);
    assert_eq!(session.main_view.active_index, 0);
    assert_eq!(
        session.main_view.files.len(),
        1,
        "a File without filename is skipped"
    );
    let f = &session.main_view.files[0];
    assert!(!f.rtl && !f.pinned && !f.user_read_only);
    assert_eq!((f.encoding, f.tab_colour), (1252, 7));
    assert_eq!(f.position.start_pos, -5);
    assert_eq!(f.position.scroll_width, 1);
    assert_eq!(f.map.kbyte_in_doc, 0, "present but empty is 0");
    assert_eq!(f.map.width, -1);
    assert_eq!(f.lang, "");
    assert_eq!(f.marks, [0]);
    // "abc" reads as 0; the 64-bit overflow saturates at LLONG_MAX.
    assert_eq!(f.folds, [0, i64::MAX as u64]);
    assert_eq!(session.file_browser, None);
}

/// A minimal session whose files carry the given extra attribute text and children.
fn session_xml(files: &[(&str, &str, &str)]) -> String {
    let files: String = files
        .iter()
        .map(|(name, extra, children)| {
            format!("<File filename=\"{name}\"{extra}>{children}</File>")
        })
        .collect();
    format!(
        "<NotepadPlus><Session activeView=\"0\"><mainView activeIndex=\"0\">{files}</mainView><subView activeIndex=\"0\" /></Session></NotepadPlus>"
    )
}

/// SES-WRITE-2: unknown attributes and elements survive a rewrite, and follow their file, line,
/// root or path, never their position.
#[test]
fn unknown_xml_survives() {
    // Every level.
    let file = parse(
        r#"<NotepadPlus version="9"><Session activeView="0" s="1"><mainView activeIndex="0" v="2"><File filename="a"><Note x="y">text</Note></File><Tabs /></mainView><subView activeIndex="0" /><Plugin id="p"><Item /></Plugin><FileBrowser latestSelectedItem="" b="3"><root foldername="/r" r="4"><expanded path="/r/x" e="5" /><Meta /></root><Other /></FileBrowser></Session><Future /></NotepadPlus>"#,
    );
    let text = written(&file);
    for kept in [
        r#"<NotepadPlus version="9">"#,
        r#"<Session activeView="0" s="1">"#,
        r#"<mainView activeIndex="0" v="2">"#,
        "<Note x=\"y\">text</Note>",
        "<Tabs />",
        "<Plugin id=\"p\">\r\n            <Item />\r\n        </Plugin>",
        r#"<FileBrowser latestSelectedItem="" b="3">"#,
        r#"<root foldername="/r" r="4">"#,
        r#"<expanded path="/r/x" e="5" />"#,
        "<Meta />",
        "<Other />",
        "<Future />",
    ] {
        assert!(text.contains(kept), "{kept} in\n{text}");
    }
    // Unknown elements come after all the known ones (`<FileBrowser>` included), in file order.
    assert!(text.find("</FileBrowser>").expect("present") < text.find("<Plugin").expect("present"));
    assert!(text.find("<Tabs />").expect("present") < text.find("</mainView>").expect("present"));

    // A file replaced by another in its place does not inherit its content; one that stays does.
    let mut file = parse(&session_xml(&[
        ("A", " keepA=\"1\"", "<OfA />"),
        ("B", " keepB=\"1\"", ""),
    ]));
    let b = file.session.main_view.files[1].clone();
    file.session.main_view.files = vec![FileEntry::new("C"), b];
    let text = written(&file);
    assert!(!text.contains("keepA") && !text.contains("<OfA />"));
    assert!(text.contains(r#"filename="B""#) && text.contains(r#"keepB="1""#));

    // A file moved to the other view keeps its content.
    let mut file = parse(&session_xml(&[("A", " keepA=\"1\"", ""), ("B", "", "")]));
    let a = file.session.main_view.files.remove(0);
    file.session.sub_view.files.push(a);
    let text = written(&file);
    let sub = &text[text.find("<subView").expect("present")..];
    assert!(sub.contains(r#"keepA="1""#), "{text}");

    // Mark and Fold content follows its line: removed with its line, kept through reordering.
    let children = r#"<Mark line="10" note="A"><line future="A" /></Mark><Mark line="20" note="B" /><Fold line="10" foldNote="C" /><Fold line="20" foldNote="D" />"#;
    let mut file = parse(&session_xml(&[("a", "", children)]));
    file.session.main_view.files[0].marks = vec![20, 10];
    file.session.main_view.files[0].folds = vec![20];
    let text = written(&file);
    let marks: Vec<&str> = text
        .match_indices("<Mark ")
        .map(|(at, _)| &text[at..])
        .collect();
    assert!(
        marks[0].starts_with(r#"<Mark line="20" note="B" />"#),
        "{text}"
    );
    assert!(
        marks[1].starts_with("<Mark line=\"10\" note=\"A\">\r\n"),
        "{text}"
    );
    assert!(text.contains(r#"<line future="A" />"#));
    assert!(text.contains(r#"<Fold line="20" foldNote="D" />"#));
    assert!(!text.contains("foldNote=\"C\""));

    // A session built from nothing has nothing to carry.
    let plain = SessionFile::from(file.session.clone());
    assert!(!written(&plain).contains("note="));
}

/// Two tabs of one file name each keep their own unknown content: it follows the element an
/// entry was read from, not the name (SES-WRITE-2).
#[test]
fn unknown_xml_follows_its_entry_not_its_name() {
    let two = session_xml(&[
        ("a", " meta=\"A\"", "<OfA />"),
        ("a", " meta=\"B\"", "<OfB />"),
    ]);
    // The first is closed: the survivor keeps B.
    let mut file = parse(&two);
    file.session.main_view.files.remove(0);
    let text = written(&file);
    assert!(
        text.contains(r#"meta="B""#) && text.contains("<OfB />"),
        "{text}"
    );
    assert!(
        !text.contains(r#"meta="A""#) && !text.contains("<OfA />"),
        "{text}"
    );

    // The two swap places: each keeps its own.
    let mut file = parse(&two);
    file.session.main_view.files.swap(0, 1);
    let text = written(&file);
    let b = text.find(r#"meta="B""#).expect("B kept");
    let a = text.find(r#"meta="A""#).expect("A kept");
    assert!(b < a, "{text}");
    assert!(text.find("<OfB />").expect("OfB") < text.find("<OfA />").expect("OfA"));

    // A new tab of the same name carries nothing.
    let mut file = parse(&two);
    file.session.main_view.files = vec![FileEntry::new("a")];
    let text = written(&file);
    assert!(!text.contains("meta=") && !text.contains("<Of"), "{text}");
}

/// A File Browser root keeps the content of the element it was read from, and an expanded path
/// the content of its path: reordering, or closing one of two roots of one folder, moves nothing.
#[test]
fn unknown_xml_follows_its_root_and_path() {
    let browser = |roots: &str| {
        format!(
            "<NotepadPlus><Session activeView=\"0\"><mainView activeIndex=\"0\" /><subView activeIndex=\"0\" /><FileBrowser latestSelectedItem=\"\">{roots}</FileBrowser></Session></NotepadPlus>"
        )
    };
    // Two roots and two paths change places.
    let mut file = parse(&browser(
        r#"<root foldername="/r1" r="1"><expanded path="/r1/a" e="a" /><expanded path="/r1/b" e="b" /><M1 /></root><root foldername="/r2" r="2"><M2 /></root>"#,
    ));
    let roots = &mut file.session.file_browser.as_mut().expect("browser").roots;
    roots.swap(0, 1);
    roots[1].expanded.swap(0, 1);
    let text = written(&file);
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle} in\n{text}"))
    };
    assert!(at(r#"<root foldername="/r2" r="2">"#) < at("<M2 />"));
    assert!(at("<M2 />") < at(r#"<root foldername="/r1" r="1">"#));
    assert!(at(r#"<expanded path="/r1/b" e="b" />"#) < at(r#"<expanded path="/r1/a" e="a" />"#));
    assert!(at(r#"<expanded path="/r1/a" e="a" />"#) < at("<M1 />"));

    // Two roots of one folder: closing the first keeps the second's content.
    let mut file = parse(&browser(
        r#"<root foldername="/r" r="A"><MA /></root><root foldername="/r" r="B"><MB /></root>"#,
    ));
    file.session
        .file_browser
        .as_mut()
        .expect("browser")
        .roots
        .remove(0);
    let text = written(&file);
    assert!(
        text.contains(r#"<root foldername="/r" r="B">"#) && text.contains("<MB />"),
        "{text}"
    );
    assert!(
        !text.contains(r#"r="A""#) && !text.contains("<MA />"),
        "{text}"
    );

    // A new root of an old folder name carries nothing.
    let mut file = parse(&browser(r#"<root foldername="/r" r="A" />"#));
    file.session.file_browser.as_mut().expect("browser").roots = vec![BrowserRoot {
        folder: "/r".into(),
        ..BrowserRoot::default()
    }];
    assert!(!written(&file).contains(r#"r="A""#));
}

/// The namespace of `local` elements and of `local` attributes in `text`, as an XML reader
/// resolves them.
fn namespaces(text: &str, local: &str) -> Vec<Option<String>> {
    let document = roxmltree::Document::parse(text).expect("well-formed");
    let mut found = Vec::new();
    for node in document.descendants().filter(|n| n.is_element()) {
        if node.tag_name().name() == local {
            found.push(node.tag_name().namespace().map(str::to_owned));
        }
        for attribute in node.attributes().filter(|a| a.name() == local) {
            found.push(attribute.namespace().map(str::to_owned));
        }
    }
    found
}

/// Carried content keeps the namespace its prefixes had where it was read: a subtree or
/// attribute moved out of the scope of its declaration gets the declaration, also over a
/// different binding of the same prefix at its new place, and nothing is added where the binding
/// already holds.
#[test]
fn carried_xml_keeps_its_namespaces() {
    let input = r#"<NotepadPlus><Session activeView="0"><mainView activeIndex="0" xmlns:p="urn:a"><File filename="a" p:mark="1"><p:Meta /></File></mainView><subView activeIndex="0" SUB /></Session></NotepadPlus>"#;
    for sub in ["", r#"xmlns:p="urn:b""#] {
        let mut file = parse(&input.replace("SUB", sub));
        // Unmoved: the declaration on mainView still holds, so nothing is added.
        let text = written(&file);
        assert!(
            text.contains(r#"<File "#) && text.contains("<p:Meta />"),
            "{text}"
        );
        assert_eq!(namespaces(&text, "Meta"), [Some("urn:a".into())]);

        // Moved to the sub view.
        let entry = file.session.main_view.files.remove(0);
        file.session.sub_view.files.push(entry);
        let text = written(&file);
        let again = SessionFile::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{text}"));
        assert_eq!(again.session, file.session);
        assert_eq!(namespaces(&text, "Meta"), [Some("urn:a".into())], "{text}");
        assert_eq!(namespaces(&text, "mark"), [Some("urn:a".into())], "{text}");
        assert_eq!(written(&again), text, "a fixed point");
    }
}

/// SES-WRITE-2's caller duty: a rebuilt session keeps its unknown content when it is assigned to
/// the file that was read, origins copied over; `SessionFile::from` starts with no file.
#[test]
fn a_rebuilt_session_carries_only_through_its_file() {
    let file = parse(&session_xml(&[("a", r#" future="kept""#, "<Future />")]));
    let mut rebuilt = Session::default();
    let mut entry = FileEntry::new("a");
    entry.origin = file.session.main_view.files[0].origin;
    rebuilt.main_view.files.push(entry);

    let mut kept = file.clone();
    kept.session = rebuilt.clone();
    let text = written(&kept);
    assert!(
        text.contains(r#" future="kept""#) && text.contains("<Future />"),
        "{text}"
    );

    let text = written(&SessionFile::from(rebuilt));
    assert!(
        !text.contains("future") && !text.contains("Future"),
        "{text}"
    );
}

/// A declaration the writer adds for moved content goes to the nearest element it emits that
/// all of that content shares, so 1,024 tabs moved out of the view that declared their prefix
/// need one declaration, not 1,024 (the reader takes at most 1,024, STYLE-READ-4). It does not
/// move where it would rebind something that relies on another binding of the prefix.
#[test]
fn moved_content_shares_one_declaration() {
    let input = |files: &str, sub: &str| {
        format!(
            r#"<NotepadPlus xmlns:p="urn:w"><Session activeView="0"><mainView activeIndex="0" xmlns:p="urn:a">{files}</mainView><subView activeIndex="0">{sub}</subView></Session></NotepadPlus>"#
        )
    };
    let tab = |i: usize| {
        format!(r#"<File filename="f{i}" p:mark="{i}"><Mark line="1"><p:Meta /></Mark></File>"#)
    };
    let all: String = (0..1_024).map(tab).collect();
    let mut file = parse(&input(&all, ""));
    let moved = std::mem::take(&mut file.session.main_view.files);
    file.session.sub_view.files = moved;
    let text = written(&file);
    assert_eq!(
        text.matches("xmlns:p=").count(),
        3,
        "NotepadPlus, mainView, subView"
    );
    assert!(text.contains(r#"<subView activeIndex="0" xmlns:p="urn:a">"#));
    let a = Some("urn:a".to_owned());
    assert_eq!(namespaces(&text, "mark"), vec![a.clone(); 1_024]);
    assert_eq!(namespaces(&text, "Meta"), vec![a.clone(); 1_024]);
    let again = SessionFile::parse(text.as_bytes()).expect("reads back");
    assert_eq!(again.session, file.session);
    assert_eq!(written(&again), text, "a fixed point");

    // Two tabs moved next to one that relies on the root's binding: each keeps its own.
    let kept = r#"<File filename="k" p:mark="w" />"#;
    let mut file = parse(&input(&(0..2).map(tab).collect::<String>(), kept));
    let moved = std::mem::take(&mut file.session.main_view.files);
    file.session.sub_view.files.extend(moved);
    let text = written(&file);
    assert!(text.contains(r#"<subView activeIndex="0">"#), "{text}");
    assert_eq!(text.matches("xmlns:p=\"urn:a\"").count(), 3, "{text}");
    let w = Some("urn:w".to_owned());
    assert_eq!(
        namespaces(&text, "mark"),
        [w, a.clone(), a.clone()],
        "{text}"
    );
    assert_eq!(namespaces(&text, "Meta"), [a.clone(), a], "{text}");

    // Blocked that way, 1,025 moved tabs are past the reader's bound: the writer says so and the
    // caller keeps its session.
    let mut file = parse(&input(&(0..1_025).map(tab).collect::<String>(), kept));
    let moved = std::mem::take(&mut file.session.main_view.files);
    file.session.sub_view.files.extend(moved);
    assert_eq!(
        file.to_bytes().err(),
        Some(FormatError::TooManyNamespaceDeclarations)
    );
}

/// SES-04 and SES-READ-1: a `session.xml` that does not parse is answered from its corruption
/// backup (`Parameters.cpp:1836-1883`).
#[test]
fn ses_04_corrupt_primary_reads_backup() {
    assert_eq!(BACKUP_SUFFIX, ".inCaseOfCorruption.bak");
    assert_eq!(FAILED_SUFFIX, ".fail2Load");
    let good = session_xml(&[("/tmp/good.txt", "", "")]);
    let other = session_xml(&[("/tmp/primary.txt", "", "")]);
    let corrupt: [(&[u8], FormatError); 4] = [
        (b"not xml at all", FormatError::Xml(String::new())),
        (b"<Something />", FormatError::WrongRoot),
        (
            b"<NotepadPlus><Nothing /></NotepadPlus>",
            FormatError::NoSession,
        ),
        (b"<NotepadPlus><Session>", FormatError::Xml(String::new())),
    ];
    for (bytes, expected) in &corrupt {
        let loaded = load(Some(bytes), Some(good.as_bytes()))
            .expect("recovers")
            .expect("a session");
        assert_eq!(loaded.source, Source::Backup);
        assert_eq!(
            loaded.file.session.main_view.files[0].file_name,
            "/tmp/good.txt"
        );
        // Without a readable backup the primary's own error comes back.
        let error = load(Some(bytes), None).expect_err("no recovery");
        let bad_backup = load(Some(bytes), Some(b"still not xml")).expect_err("no recovery");
        for error in [error, bad_backup] {
            match expected {
                FormatError::Xml(_) => assert!(matches!(error, FormatError::Xml(_)), "{error}"),
                expected => assert_eq!(&error, expected),
            }
        }
        // Writing next never copies these bytes over the good backup.
        assert_eq!(
            before_write(Some(bytes), Some(good.as_bytes())),
            BeforeWrite::QuarantinePrimaryAndRestoreBackup
        );
        assert_eq!(
            before_write(Some(bytes), None),
            BeforeWrite::OverwriteCorruptPrimary
        );
    }
    // A readable primary wins over the backup, and is what step 1 backs up.
    let loaded = load(Some(other.as_bytes()), Some(good.as_bytes()))
        .expect("present")
        .expect("present");
    assert_eq!(loaded.source, Source::Primary);
    assert_eq!(
        loaded.file.session.main_view.files[0].file_name,
        "/tmp/primary.txt"
    );
    assert_eq!(
        before_write(Some(other.as_bytes()), Some(b"junk")),
        BeforeWrite::BackUpPrimary
    );
    assert_eq!(load(None, None), Ok(None));
    assert_eq!(before_write(None, None), BeforeWrite::Nothing);
}

/// SES-EX-2: a recovery interrupted after quarantining the corrupt primary leaves only the
/// backup; a fresh reader still recovers it, and the next rewrite keeps its unknown XML.
/// The pure functions only; the same recovery on disk, through the app's launch, snapshot and
/// quit, is `lifecycle::tests::a_corrupt_session_recovers_from_its_backup_through_quit_and_launch`.
#[test]
fn ses_ex_2_interrupted_recovery() {
    // The last readable session, with content this build does not know, is the backup.
    let backup = session_xml(&[("/tmp/a.txt", " future=\"kept\"", "<Extra keep=\"1\" />")]);
    let primary: &[u8] = b"<NotepadPlus><Session>";
    assert_eq!(
        before_write(Some(primary), Some(backup.as_bytes())),
        BeforeWrite::QuarantinePrimaryAndRestoreBackup
    );

    // Interrupted after the quarantine: no primary, the backup untouched.
    let loaded = load(None, Some(backup.as_bytes()))
        .expect("recovers")
        .expect("a session");
    assert_eq!(loaded.source, Source::Backup);
    assert_eq!(
        loaded.file.session.main_view.files[0].file_name,
        "/tmp/a.txt"
    );
    assert_eq!(
        before_write(None, Some(backup.as_bytes())),
        BeforeWrite::RestoreBackup
    );

    // The next write starts from the recovered file.
    let mut file = loaded.file;
    file.session
        .main_view
        .files
        .push(FileEntry::new("/tmp/b.txt"));
    let text = written(&file);
    assert!(text.contains(r#"filename="/tmp/a.txt""#) && text.contains(r#"future="kept""#));
    assert!(text.contains(r#"<Extra keep="1" />"#));
    assert!(text.contains(r#"filename="/tmp/b.txt""#));
    assert_eq!(
        SessionFile::parse(text.as_bytes())
            .expect("present")
            .session,
        file.session
    );

    // A backup that does not parse is not a recovery, and is never restored.
    assert!(load(None, Some(b"still not xml")).is_err());
    assert_eq!(
        before_write(None, Some(b"still not xml")),
        BeforeWrite::Nothing
    );
}

/// SES-05: FILETIME is 100 ns intervals since 1601-01-01 UTC; 1970 is `EPOCH_DIFF`
/// (`ScintillaComponent/Buffer.cpp:96`). Expected ticks are `(unix seconds + 11644473600) * 10^7`.
#[test]
fn ses_05_filetime_boundaries() {
    let at = |seconds: i64| {
        if seconds >= 0 {
            UNIX_EPOCH + Duration::from_secs(seconds as u64)
        } else {
            UNIX_EPOCH - Duration::from_secs(seconds.unsigned_abs())
        }
    };
    let cases: [(i64, u64, u32, u32); 4] = [
        (-11_644_473_600, 0, 0, 0),
        (0, 116_444_736_000_000_000, 0xD53E_8000, 0x019D_B1DE),
        (
            2_147_483_648,
            137_919_572_480_000_000,
            0xD53E_8000,
            0x01E9_FD1E,
        ),
        // 2100-01-01T00:00:00Z.
        (
            4_102_444_800,
            157_469_184_000_000_000,
            0x7764_0000,
            0x022F_7163,
        ),
    ];
    for (seconds, ticks, low, high) in cases {
        let time = FileTime::from_system_time(at(seconds)).expect("in range");
        assert_eq!((time.ticks(), time.low, time.high), (ticks, low, high));
        assert_eq!(FileTime::from_ticks(ticks), time);
        assert_eq!(time.to_system_time(), Some(at(seconds)));
    }
    assert_eq!(FileTime::UNIX_EPOCH_TICKS, 116_444_736_000_000_000);
    // Before 1601 there is none; rounding is toward the past, to 100 ns.
    assert_eq!(FileTime::from_system_time(at(-11_644_473_601)), None);
    assert_eq!(
        FileTime::from_system_time(at(-11_644_473_600) - Duration::from_nanos(1)),
        None
    );
    let epoch = FileTime::UNIX_EPOCH_TICKS;
    let near = |nanos: i64| {
        let time = if nanos >= 0 {
            UNIX_EPOCH + Duration::from_nanos(nanos as u64)
        } else {
            UNIX_EPOCH - Duration::from_nanos(nanos.unsigned_abs())
        };
        FileTime::from_system_time(time).expect("present").ticks()
    };
    assert_eq!(near(99), epoch);
    assert_eq!(near(150), epoch + 1);
    assert_eq!(near(-1), epoch - 1);
    assert_eq!(near(-100), epoch - 1);
    assert_eq!(near(-101), epoch - 2);
    // The low half carries into the high half.
    assert_eq!(
        FileTime::from_ticks(0xFFFF_FFFF + 1),
        FileTime { low: 0, high: 1 }
    );
    // The last FILETIME is still a time.
    let last = FileTime::from_ticks(u64::MAX);
    assert_eq!(
        FileTime::from_system_time(last.to_system_time().expect("present")),
        Some(last)
    );

    // The attributes: `uint64Attribute` then `static_cast<DWORD>` (`Parameters.cpp:3619-3622`).
    let halves = |low: &str, high: &str| {
        parse(&session_xml(&[(
            "f",
            &format!(
                " originalFileLastModifTimestamp=\"{low}\" originalFileLastModifTimestampHigh=\"{high}\""
            ),
            "",
        )]))
        .session
        .main_view
        .files[0]
            .original_modified
    };
    assert_eq!(
        halves("4294967296", "4294967297"),
        FileTime { low: 0, high: 1 }
    );
    assert_eq!(halves("-1", "-5"), FileTime { low: 0, high: 0 });
    assert_eq!(
        halves("99999999999999999999", "0x123456789"),
        FileTime {
            low: 0xFFFF_FFFF,
            high: 0x2345_6789
        }
    );
    // Both halves at their maximum survive a write and a read, unconverted.
    let mut entry = FileEntry::new("f");
    entry.original_modified = FileTime::from_ticks(u64::MAX);
    let mut session = Session::default();
    session.main_view.files.push(entry);
    let text = written(&SessionFile::from(session));
    assert!(text.contains(
        r#"originalFileLastModifTimestamp="4294967295" originalFileLastModifTimestampHigh="4294967295""#
    ));
    assert_eq!(
        parse(&text).session.main_view.files[0].original_modified,
        FileTime::from_ticks(u64::MAX)
    );
}

/// Arbitrary bytes, every truncation of a real session, and very large sessions end in a value
/// or a typed error, never a panic, and quickly.
#[test]
fn garbage_and_huge_sessions_do_not_panic() {
    // Pseudo-random bytes, and random bytes inside a session-shaped frame.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..2_000 {
        let len = (next() % 512) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let _ = SessionFile::parse(&bytes);
        let ascii: String = bytes
            .iter()
            .map(|b| char::from(b"<>/=\"' aFileMark"[(*b % 16) as usize]))
            .collect();
        for framed in [
            format!("<NotepadPlus><Session>{ascii}</Session></NotepadPlus>"),
            format!("<NotepadPlus>{ascii}</NotepadPlus>"),
            format!("<{ascii}>"),
        ] {
            if let Ok(file) = SessionFile::parse(framed.as_bytes()) {
                let again = SessionFile::parse(&file.to_bytes().expect("writes"))
                    .expect("its own output parses");
                assert_eq!(again.session, file.session, "round {round}");
            }
        }
    }
    // Every prefix of a real session.
    let full = crlf(SES_01_WRITTEN);
    for end in 0..full.len() {
        let _ = load(Some(&full[..end]), Some(&full[..end / 2]));
    }

    // 20,000 tabs (28 attributes each) parse and write back.
    let many = |count: usize| {
        let mut session = Session::default();
        session.main_view.files = (0..count)
            .map(|i| FileEntry::new(format!("/f/{i}")))
            .collect();
        String::from_utf8(SessionFile::from(session).to_bytes().expect("writes")).expect("UTF-8")
    };
    let started = std::time::Instant::now();
    let big = SessionFile::parse(many(20_000).as_bytes()).expect("parses");
    assert_eq!(big.session.main_view.files.len(), 20_000);
    assert_eq!(big.to_bytes().expect("writes"), many(20_000).into_bytes());
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    // session.xml's own total: 4,000,000 attributes (SES-WRITE-3).
    let element: String = (0..255).map(|i| format!(" a{i}=\"\"")).collect();
    let over = format!(
        "<NotepadPlus><Session>{}</Session></NotepadPlus>",
        format!("<x{element}/>").repeat(4_000_000 / 255 + 1)
    );
    assert_eq!(
        SessionFile::parse(over.as_bytes()).err(),
        Some(FormatError::TooManyAttributes)
    );

    // A 16 MB file name, nesting past the bound, a file past the size bound.
    let long = "x".repeat(16 << 20);
    let file = parse(&session_xml(&[(&long, "", "")]));
    assert_eq!(file.session.main_view.files[0].file_name.len(), 16 << 20);
    let deep = session_xml(&[("a", "", &"<n>".repeat(100))]);
    assert_eq!(
        SessionFile::parse(deep.as_bytes()).err(),
        Some(FormatError::TooDeep)
    );
    let huge = vec![b' '; npp_core::formats::MAX_FILE_BYTES + 1];
    assert!(matches!(
        SessionFile::parse(&huge),
        Err(FormatError::TooLarge(_))
    ));
}

/// SES-WRITE-3: every entry is written, as `writeSession` writes every `<File>`
/// (`Parameters.cpp:4889-4891`), and every File Browser root and path (`:4944-4956`). pugixml
/// writes a control character in an attribute as two decimal digits (`pugixml.cpp:4061-4068`,
/// classes at `:1964-1965`), U+FFFE and U+FFFF raw (class 20 at `:1974`), and ends a value at
/// U+0000 (`while (*s)`, `:4020`); its reader decodes any of these back (`:2546-2602`), and
/// `&#0;` ends the value it is read into.
#[test]
fn ses_write_3_every_entry_is_written() {
    let mut session = Session::default();
    session.main_view.files.push(FileEntry::new("/ok/first"));
    let mut odd = FileEntry::new("/bad/\u{1F}\t\u{FFFE}");
    odd.lang = "C\u{1}".into();
    odd.backup_file_path = "/backup/a\u{FFFF}".into();
    session.main_view.files.push(odd.clone());
    session
        .main_view
        .files
        .push(FileEntry::new("/nul\u{0}tail"));
    session.main_view.active_index = 1;
    session.file_browser = Some(FileBrowser {
        selected_item: "/r/\u{1}".into(),
        roots: vec![
            BrowserRoot {
                folder: "/r".into(),
                expanded: vec!["/r/\u{1F}".into(), "/elsewhere".into()],
                ..BrowserRoot::default()
            },
            BrowserRoot::default(),
        ],
    });
    let bytes = SessionFile::from(session).to_bytes().expect("writes");
    let file = |name: &str, lang: &str, backup: &str| {
        format!(
            "            <File firstVisibleLine=\"0\" xOffset=\"0\" scrollWidth=\"1\" startPos=\"0\" endPos=\"0\" selMode=\"0\" offset=\"0\" wrapCount=\"0\" lang=\"{lang}\" encoding=\"-1\" userReadOnly=\"no\" filename=\"{name}\" backupFilePath=\"{backup}\" originalFileLastModifTimestamp=\"0\" originalFileLastModifTimestampHigh=\"0\" tabColourId=\"-1\" RTL=\"no\" tabPinned=\"no\" mapFirstVisibleDisplayLine=\"-1\" mapFirstVisibleDocLine=\"-1\" mapLastVisibleDocLine=\"-1\" mapNbLine=\"-1\" mapHigherPos=\"-1\" mapWidth=\"-1\" mapHeight=\"-1\" mapKByteInDoc=\"512\" mapWrapIndentMode=\"-1\" mapIsWrap=\"no\" />\n"
        )
    };
    let expected = [
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<NotepadPlus>\n    <Session activeView=\"0\">\n        <mainView activeIndex=\"1\">\n".to_owned(),
        file("/ok/first", "", ""),
        file("/bad/&#31;&#09;\u{FFFE}", "C&#01;", "/backup/a\u{FFFF}"),
        file("/nul", "", ""),
        "        </mainView>\n        <subView activeIndex=\"0\" />\n        <FileBrowser latestSelectedItem=\"/r/&#01;\">\n            <root foldername=\"/r\">\n                <expanded path=\"/r/&#31;\" />\n                <expanded path=\"/elsewhere\" />\n            </root>\n            <root foldername=\"\" />\n        </FileBrowser>\n    </Session>\n</NotepadPlus>\n".to_owned(),
    ]
    .concat();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        String::from_utf8_lossy(&crlf(&expected))
    );

    let back = load(Some(&bytes), None)
        .expect("reads back")
        .expect("a session")
        .file
        .session;
    let files = &back.main_view.files;
    assert_eq!(files.len(), 3);
    assert_eq!(files[1], odd, "entry and its backup intact");
    assert_eq!(files[2].file_name, "/nul");
    assert_eq!(back.main_view.active_index, 1);
    // The reader drops the empty root and the path outside its root, as upstream does.
    let browser = back.file_browser.expect("browser");
    assert_eq!(browser.selected_item, "/r/\u{1}");
    assert_eq!(browser.roots.len(), 1);
    assert_eq!(browser.roots[0].expanded, ["/r/\u{1F}"]);

    // References Notepad++ never writes read as pugixml reads them too.
    let file = parse(&session_xml(&[(
        "a&#x1;&#0;rest",
        " lang=\"&#11;&#x1f;\u{FFFF}\"",
        "",
    )]));
    let entry = &file.session.main_view.files[0];
    assert_eq!(entry.file_name, "a\u{1}");
    assert_eq!(entry.lang, "\u{B}\u{1F}\u{FFFF}");

    // Numbers the reader cannot read back.
    for session in [
        Session {
            active_view: i32::MAX as usize + 1,
            ..Session::default()
        },
        {
            let mut session = Session::default();
            session.sub_view.active_index = i32::MAX as usize + 1;
            session
        },
        {
            let mut session = Session::default();
            let mut entry = FileEntry::new("f");
            entry.folds = vec![i64::MAX as u64 + 1];
            session.main_view.files.push(entry);
            session
        },
    ] {
        assert!(matches!(
            SessionFile::from(session).to_bytes(),
            Err(FormatError::OutOfRange(_))
        ));
    }

    // Output past the reader's bounds: one element over 256 attributes once the writer's are
    // added, and a file over 64 MiB.
    let unknown: String = (0..230).map(|i| format!(" u{i}=\"\"")).collect();
    let file = parse(&session_xml(&[("a", &unknown, "")]));
    assert_eq!(file.to_bytes().err(), Some(FormatError::TooManyAttributes));
    let mut session = Session::default();
    session.main_view.files = (0..2)
        .map(|_| FileEntry::new("x".repeat(40 << 20)))
        .collect();
    assert!(matches!(
        SessionFile::from(session).to_bytes(),
        Err(FormatError::TooLarge(_))
    ));
}

/// The invariant: whatever `to_bytes` returns, `load` reads back to the same session as the reader
/// sees it. Sessions are generated with the characters XML cannot carry, escapes,
/// line ends, extreme numbers and File Browser paths the reader drops, then a 40,000-tab session.
#[test]
fn writer_output_always_reads_back() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let numbers = [0, 1, -1, i64::MIN, i64::MAX, 512, 1 << 40];
    for round in 0..300 {
        let mut session = Session {
            active_view: rng.below(3) as usize,
            ..Session::default()
        };
        for view in [&mut session.main_view, &mut session.sub_view] {
            view.active_index = rng.below(6) as usize;
            for _ in 0..rng.below(5) {
                let mut entry = FileEntry::new(rng.text());
                entry.lang = rng.text();
                entry.backup_file_path = rng.text();
                entry.position.start_pos = numbers[rng.below(7) as usize];
                entry.map.kbyte_in_doc = numbers[rng.below(7) as usize];
                entry.encoding = rng.next() as i32;
                entry.tab_colour = rng.next() as i32;
                entry.original_modified = FileTime::from_ticks(rng.next());
                entry.user_read_only = rng.below(2) == 0;
                entry.monitoring = rng.below(2) == 0;
                entry.rtl = rng.below(2) == 0;
                entry.untitled_tab_renamed = rng.below(2) == 0;
                for _ in 0..rng.below(3) {
                    let line = rng.next() >> 1;
                    entry.marks.push(line);
                }
                for _ in 0..rng.below(3) {
                    let line = rng.below(100);
                    entry.folds.push(line);
                }
                view.files.push(entry);
            }
        }
        if rng.below(2) == 0 {
            let mut browser = FileBrowser {
                selected_item: rng.text(),
                roots: Vec::new(),
            };
            for _ in 0..rng.below(3) {
                let folder = rng.text();
                let mut expanded = Vec::new();
                for _ in 0..rng.below(4) {
                    let tail = rng.text();
                    expanded.push(format!("{folder}{tail}"));
                }
                expanded.push(rng.text());
                browser.roots.push(BrowserRoot {
                    folder,
                    expanded,
                    ..BrowserRoot::default()
                });
            }
            session.file_browser = Some(browser);
        }
        check_reads_back(&session, round);
    }
    let mut session = Session::default();
    session.main_view.files = (0..40_000)
        .map(|i| FileEntry::new(format!("/f/{i}")))
        .collect();
    check_reads_back(&session, 300);
}

/// xorshift64: reproducible input without a dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// Up to seven characters: escapes, line ends, non-ASCII, and characters XML cannot carry.
    fn text(&mut self) -> String {
        const ALPHABET: [char; 18] = [
            'a',
            '/',
            '&',
            '<',
            '>',
            '"',
            '\'',
            '\t',
            '\n',
            '\r',
            ' ',
            'é',
            '\u{1}',
            '\u{FFFF}',
            '\u{FFFE}',
            '\u{0}',
            '\u{1F600}',
            'A',
        ];
        let len = self.below(8);
        (0..len)
            .map(|_| ALPHABET[self.below(18) as usize])
            .collect()
    }
}

/// The reader's view of a string: pugixml ends a value at U+0000 (`pugixml.cpp:4020`).
fn c_str(text: &str) -> String {
    text.split('\0').next().unwrap_or("").to_owned()
}

/// `session` written and read back, compared with `session` as the reader sees it: strings end
/// at U+0000, a monitored tab is not read-only, and roots and paths the reader drops are gone.
fn check_reads_back(session: &Session, round: usize) {
    let bytes = SessionFile::from(session.clone())
        .to_bytes()
        .unwrap_or_else(|e| panic!("round {round}: {e}"));
    let back = SessionFile::parse(&bytes)
        .unwrap_or_else(|e| panic!("round {round}: {e}"))
        .session;
    let loaded = load(Some(&bytes), None).expect("loads").expect("a session");
    assert_eq!(loaded.file.session, back);

    let mut expected = session.clone();
    for view in [&mut expected.main_view, &mut expected.sub_view] {
        for entry in &mut view.files {
            entry.file_name = c_str(&entry.file_name);
            entry.lang = c_str(&entry.lang);
            entry.backup_file_path = c_str(&entry.backup_file_path);
            entry.user_read_only &= !entry.monitoring;
            entry.monitoring = false;
        }
    }
    if let Some(browser) = &mut expected.file_browser {
        browser.selected_item = c_str(&browser.selected_item);
        browser.roots = std::mem::take(&mut browser.roots)
            .into_iter()
            .filter_map(|mut root| {
                root.folder = c_str(&root.folder);
                if root.folder.is_empty() {
                    return None;
                }
                let lower = root.folder.to_lowercase();
                let mut kept: Vec<String> = Vec::new();
                for path in root.expanded.iter().map(|p| c_str(p)) {
                    let dropped = path.is_empty()
                        || !path.to_lowercase().starts_with(&lower)
                        || kept.iter().any(|k| k.to_lowercase() == path.to_lowercase());
                    if !dropped {
                        kept.push(path);
                    }
                }
                root.expanded = kept;
                Some(root)
            })
            .collect();
    }
    assert_eq!(back, expected, "round {round}");
    // What was read writes the same bytes, and when the reader dropped no root or path, those are
    // the first write's bytes.
    let again = SessionFile::parse(&bytes)
        .expect("reads")
        .to_bytes()
        .expect("writes");
    let parts = |session: &Session| {
        session
            .file_browser
            .as_ref()
            .map(|b| b.roots.iter().map(|r| 1 + r.expanded.len()).sum::<usize>())
    };
    if parts(session) == parts(&expected) {
        assert_eq!(again, bytes, "round {round}");
    }
    let third = SessionFile::parse(&again)
        .expect("reads")
        .to_bytes()
        .expect("writes");
    assert_eq!(third, again, "round {round}");
}

/// Reader bounds: every node counts against the 4,000,000-node total, whatever its kind and
/// wherever it falls. `NotepadPlus`, `Session` and 3,999,998 empty CDATA sections are exactly the
/// limit, so the 1,000 elements after them are over it.
#[test]
fn every_node_counts_against_the_limit() {
    let cdata = "<![CDATA[]]>".repeat(3_999_998);
    let at_limit = format!("<NotepadPlus><Session>{cdata}</Session></NotepadPlus>");
    assert!(SessionFile::parse(at_limit.as_bytes()).is_ok());
    for tail in ["<a/>", "<!--c-->"] {
        let over = format!(
            "<NotepadPlus><Session>{cdata}{}</Session></NotepadPlus>",
            tail.repeat(1_000)
        );
        assert_eq!(
            SessionFile::parse(over.as_bytes()).err(),
            Some(FormatError::TooManyNodes),
            "{tail}"
        );
    }
}

/// CFG-DEV-12: `tesseraFormat` carries a payload's Unicode mode and EOL mode, written after
/// `tabPinned` only when set, read back as written; a value it does not know reads as none.
#[test]
fn tessera_format_round_trips() {
    use npp_core::doc::{Eol, UniMode};
    use npp_core::formats::session::PayloadFormat;
    let mut session = Session::default();
    let mut entry = FileEntry::new("/a.txt");
    entry.payload_format = Some(PayloadFormat {
        mode: UniMode::Utf8,
        eol: Some(Eol::Windows),
    });
    let mut plain = FileEntry::new("/b.txt");
    plain.payload_format = Some(PayloadFormat {
        mode: UniMode::Utf16LeNoBom,
        eol: None,
    });
    session.main_view.files = vec![entry, plain, FileEntry::new("/c.txt")];
    let text = written(&SessionFile::from(session.clone()));
    assert!(
        text.contains(r#"tabPinned="no" tesseraFormat="utf8-bom crlf""#),
        "{text}"
    );
    assert!(text.contains(r#"tesseraFormat="utf16le none""#), "{text}");
    assert_eq!(text.matches("tesseraFormat").count(), 2, "{text}");
    assert_eq!(
        parse(&text).session.main_view.files,
        session.main_view.files
    );
    assert_eq!(PayloadFormat::parse("utf8 lf2"), None);
    assert_eq!(PayloadFormat::parse("ebcdic lf"), None);
}
