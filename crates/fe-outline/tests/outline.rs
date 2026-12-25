//! Cache/revision, cancellation and hierarchy contracts adapted from Code-OSS:
//! src/vs/editor/contrib/documentSymbols/test/browser/outlineModel.test.ts
//! Copyright (c) Microsoft Corporation. MIT; docs/parity/CODE-OSS-LICENSE.txt.
use fe_buffer::{Document, Position};
use fe_outline::{Input, Limit, Outline, Status, SymbolKind, MAX_BYTES, MAX_SYMBOLS};
use fe_syntax::Language;
use std::{path::Path, sync::atomic::AtomicBool};

fn build(path: &str, text: &str) -> (Outline, Document) {
    let path = Path::new(path);
    let doc = Document::from(text);
    let outline = Outline::parse(Input::capture(path, Language::from_path(path), &doc));
    (outline, doc)
}

#[test]
fn rust_declarations_nested_members_and_distinct_spans() {
    let src = "mod m {\n    struct Thing { a: i32 }\n    enum E { A, B { k: u8 } }\n    trait T { fn go(); }\n    impl T for Thing { fn go() {} }\n    const C: i32 = 1;\n    macro_rules! demo { () => {} }\n    fn outer() { fn inner() {} }\n}\n";
    let path = Path::new("a.rs");
    let (o, doc) = build("a.rs", src);
    assert_eq!(o.status(), Status::Complete);
    let rows = o.symbols();
    let list: Vec<_> = rows
        .iter()
        .map(|r| (r.name.as_str(), r.kind, r.depth))
        .collect();
    use SymbolKind::*;
    assert_eq!(
        list,
        vec![
            ("m", Module, 0),
            ("Thing", Struct, 1),
            ("a", Field, 2),
            ("E", Enum, 1),
            ("A", EnumMember, 2),
            ("B", EnumMember, 2),
            ("k", Field, 3),
            ("T", Interface, 1),
            ("go", Method, 2),
            ("Thing", Implementation, 1),
            ("go", Method, 2),
            ("C", Constant, 1),
            ("demo", Macro, 1),
            ("outer", Function, 1),
            ("inner", Function, 2),
        ]
    );
    for r in rows {
        assert_eq!(
            o.navigation(r.id, path, Language::Rust, &doc),
            Some(r.selection.clone())
        );
        assert_eq!(doc.text_in_bytes(r.selection.clone()).unwrap(), r.name);
        assert_eq!(
            doc.byte_to_position(r.range.start).unwrap(),
            r.range_positions.start
        );
        assert_eq!(
            doc.byte_to_position(r.range.end).unwrap(),
            r.range_positions.end
        );
        if let Some(parent) = r.parent {
            let p = o.symbol(parent).unwrap();
            assert!(p.range.start <= r.range.start && p.range.end >= r.range.end);
            assert_eq!(p.depth + 1, r.depth);
        }
    }
    let i = rows.last().unwrap();
    assert_eq!(o.enclosing(i.selection.start), Some(i.id));
    let same: Vec<_> = rows.iter().filter(|r| r.name == "go").collect();
    assert_ne!(same[0].id, same[1].id);
}

#[test]
fn typescript_and_jsx_use_real_syntax_nodes_not_regex_matches() {
    let src = "interface I { field: number; f(): void }\ntype X = string;\nenum E { A, B = 3 }\nclass C { constructor() {} private n = 0; m() {} }\nconst arrow = () => <div>Hello</div>;\nconst object = {nested: {value: 2}, method() {}};\n// function ghost() {}\nconst s = 'class Fake {}';";
    let (o, _) = build("a.tsx", src);
    assert_eq!(o.status(), Status::Complete);
    let rows: Vec<_> = o
        .symbols()
        .iter()
        .map(|r| (r.name.as_str(), r.kind, r.depth))
        .collect();
    use SymbolKind::*;
    assert_eq!(
        rows,
        vec![
            ("I", Interface, 0),
            ("field", Field, 1),
            ("f", Method, 1),
            ("X", TypeAlias, 0),
            ("E", Enum, 0),
            ("A", EnumMember, 1),
            ("B", EnumMember, 1),
            ("C", Class, 0),
            ("constructor", Constructor, 1),
            ("n", Field, 1),
            ("m", Method, 1),
            ("arrow", Function, 0),
            ("object", Object, 0),
            ("nested", Object, 1),
            ("value", Property, 2),
            ("method", Method, 1),
            ("s", Constant, 0),
        ]
    );
    let (js, _) = build(
        "a.js",
        "export class C { prop=1; run() {} }\nconst fn = () => {}; // function nope() {}",
    );
    assert_eq!(js.status(), Status::Complete);
    assert_eq!(
        js.symbols()
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["C", "prop", "run", "fn"]
    );
    let (ts, _) = build("a.ts", "namespace N { export function f() {} }");
    assert_eq!(
        ts.symbols()
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["N", "f"]
    );
}

#[test]
fn python_decorated_methods_unicode_crlf_and_standalone_cr() {
    let src = "class Καλημέρα:\r\n    count = 1\r\n    @decorator\r\n    def __init__(self):\r\n        pass\r    def 世界(self):\r        def nested():\r            pass\r        return nested\r";
    let (o, doc) = build("x.py", src);
    assert_eq!(o.status(), Status::Complete);
    use SymbolKind::*;
    let rows = o.symbols();
    assert_eq!(
        rows.iter()
            .map(|r| (r.name.as_str(), r.kind, r.depth))
            .collect::<Vec<_>>(),
        [
            ("Καλημέρα", Class, 0),
            ("count", Field, 1),
            ("__init__", Constructor, 1),
            ("世界", Method, 1),
            ("nested", Function, 2),
        ]
    );
    assert_eq!(rows[2].range_positions.start.line, 2);
    assert_eq!(rows[2].position.line, 3);
    assert_eq!(
        rows[3].position,
        Position {
            line: 5,
            utf16_column: 8
        }
    );
    assert_eq!(
        doc.text_in_bytes(rows[3].selection.clone()).unwrap(),
        "世界"
    );
}

#[test]
fn json_keys_nested_and_utf16_offsets_from_original_bytes() {
    let (o, doc) = build("x.json", r#"{"😀": {"b": 1}, "z": [{"x":3}]}"#);
    assert_eq!(o.status(), Status::Complete);
    let rows = o.symbols();
    assert_eq!(
        rows.iter()
            .map(|r| (r.name.as_str(), r.depth))
            .collect::<Vec<_>>(),
        [("\"😀\"", 0), ("\"b\"", 1), ("\"z\"", 0), ("\"x\"", 1)]
    );
    assert_eq!(rows[1].position.utf16_column, 8);
    assert_eq!(
        doc.byte_to_position(rows[3].selection.start).unwrap(),
        rows[3].position
    );
}

// Adapted from OutlineModel#create, cached: same content+revision remains
// current; subsequent version invalidates even if undo restores prior bytes.
#[test]
fn exact_cache_guard_rejects_edit_undo_wrong_file_and_reused_revision() {
    let path = Path::new("x.rs");
    let (o, mut doc) = build("x.rs", "fn foo() {}\n");
    let id = o.symbols()[0].id;
    assert!(o.is_current(path, Language::Rust, &doc));
    assert_eq!(o.navigation(id, path, Language::Rust, &doc), Some(3..6));
    assert!(o
        .navigation(id, Path::new("y.rs"), Language::Rust, &doc)
        .is_none());
    assert!(o.navigation(id, path, Language::Python, &doc).is_none());
    let other = Document::from("fn bar() {}\n");
    assert_eq!(other.revision(), doc.revision());
    assert!(o.navigation(id, path, Language::Rust, &other).is_none());
    doc.replace_bytes(3..6, "qux").unwrap();
    assert!(!o.is_current(path, Language::Rust, &doc));
    assert!(doc.undo());
    assert!(!o.is_current(path, Language::Rust, &doc));
    let fresh = Outline::parse(Input::capture(path, Language::Rust, &doc));
    assert!(fresh.navigation(id, path, Language::Rust, &doc).is_none());
}

// Adapted from OutlineModel#create, a reply after cancellation builds no outline.
#[test]
fn cancellation_never_publishes_rows() {
    let doc = Document::from("fn real() {}");
    let path = Path::new("a.rs");
    let o = Outline::parse_with_cancel(
        Input::capture(path, Language::Rust, &doc),
        &AtomicBool::new(true),
    );
    assert_eq!(o.status(), Status::Cancelled);
    assert!(o.symbols().is_empty());
    assert!(!o.is_current(path, Language::Rust, &doc));
}
#[test]
fn unsupported_oversized_and_bounded_symbol_output() {
    let (o, _) = build("a.txt", "fn never() {}");
    assert_eq!(o.status(), Status::Unsupported);
    assert!(o.symbols().is_empty());
    let (o, _) = build("a.rs", &" ".repeat(MAX_BYTES + 1));
    assert_eq!(o.status(), Status::Limited(Limit::DocumentBytes));
    assert!(o.symbols().is_empty());
    let src = (0..MAX_SYMBOLS + 8)
        .map(|i| format!("fn f{i}(){{}}\n"))
        .collect::<String>();
    let (o, _) = build("many.rs", &src);
    assert!(matches!(o.status(), Status::Limited(_)));
    assert!(o.symbols().len() <= MAX_SYMBOLS);
    let unique = o
        .symbols()
        .iter()
        .map(|r| r.id)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(unique.len(), o.symbols().len());
}

#[test]
fn error_recovery_does_not_invent_names_or_multiline_control_labels() {
    let (o, _) = build("a.rs", "fn ok() {}\nfn (");
    assert_eq!(o.status(), Status::RecoveredSyntax);
    assert!(o.symbols().iter().any(|r| r.name == "ok"));
    assert!(o.symbols().iter().all(|r| !r.name.is_empty()));
    let (o, _) = build("x.json", "{\"\u{202e}name\":1}");
    assert_eq!(o.symbols()[0].name, "\"\\u{202e}name\"");
}

#[test]
fn identical_replacement_document_is_not_the_same_parse_identity() {
    let path = Path::new("same.rs");
    let original = Document::from("fn same() {}");
    let replacement = Document::from("fn same() {}");
    assert_eq!(original.revision(), replacement.revision());
    assert_eq!(original.change_epoch(), replacement.change_epoch());
    assert_ne!(original.instance_id(), replacement.instance_id());
    let input = Input::capture(path, Language::Rust, &original);
    assert!(input.is_current(path, Language::Rust, &original));
    assert!(!input.is_current(path, Language::Rust, &replacement));
    let outline = Outline::parse(input);
    let id = outline.symbols()[0].id;
    assert_eq!(
        outline.navigation(id, path, Language::Rust, &original),
        Some(3..7)
    );
    assert!(outline
        .navigation(id, path, Language::Rust, &replacement)
        .is_none());
}
