use fe_find::{Error, Finder, Options, MAX_PATTERN_BYTES, MAX_REPLACEMENT_BYTES, MAX_RESULTS};

fn literal(pattern: &str) -> Finder {
    Finder::new(pattern, Options::default()).unwrap()
}
fn regex(pattern: &str) -> Finder {
    Finder::new(pattern, Options { regex: true, ..Options::default() }).unwrap()
}

#[test]
fn literal_case_and_word_separator_semantics() {
    let text = "Cat cat catfish cat_cat (cat) cat. cat-東京 東京cat";
    let literal = literal("cat");
    assert_eq!(literal.find_all(text).unwrap().matches.len(),9);
    let case = Finder::new("cat", Options { match_case: true, ..Options::default() }).unwrap();
    assert_eq!(case.find_all(text).unwrap().matches.len(),8);
    let whole = Finder::new("cat",Options { whole_word:true, ..Options::default() }).unwrap();
    let hits = whole.find_all(text).unwrap().matches;
    assert_eq!(hits.len(),5,"{hits:?}");
    let dot = Finder::new(".",Options { whole_word:true, ..Options::default() }).unwrap();
    assert_eq!(dot.find_all("a.b").unwrap().matches.len(),1);
    let escaped = literal.find_all("c.t").unwrap();
    assert!(escaped.matches.is_empty());
    assert_eq!(Finder::new("c.t", Options::default()).unwrap().find_all("cat c.t").unwrap().matches.len(),1);
}

#[test]
fn forward_reverse_wrap_and_current_selection() {
    let text = "one xx one";
    let f = literal("one");
    let first = f.find_next(text,0,None).unwrap().unwrap();
    assert_eq!(first.bytes,0..3);
    let next = f.find_next(text,3,Some(&first.bytes)).unwrap().unwrap();
    assert_eq!(next.bytes,7..10);
    let wrapped = f.find_next(text,10,Some(&next.bytes)).unwrap().unwrap();
    assert_eq!(wrapped.bytes,0..3);
    let previous=f.find_previous(text,0,Some(&first.bytes)).unwrap().unwrap();
    assert_eq!(previous.bytes,7..10);
    let no_wrap=Finder::new("one",Options { wrap:false,..Options::default() }).unwrap();
    assert!(no_wrap.find_next(text,10,None).unwrap().is_none());
    assert!(no_wrap.find_previous(text,0,None).unwrap().is_none());
    let single = literal("one");
    assert_eq!(single.find_next("one",3,Some(&(0..3))).unwrap().unwrap().bytes,0..3);
}

#[test]
fn unicode_byte_scalar_utf16_ranges_preserve_crlf() {
    let text = "😀é\r\n猫 café\r\n";
    let hits = literal("猫 café").find_all(text).unwrap().matches;
    assert_eq!(hits[0].bytes,8..17);
    assert_eq!(hits[0].chars,4..10);
    assert_eq!(hits[0].utf16,5..11);
    let across = regex(r"é\n猫").find_all(text).unwrap().matches;
    assert_eq!(&text[across[0].bytes.clone()],"é\r\n猫");
    assert_eq!(across[0].bytes,4..11);
    assert_eq!(across[0].chars,1..5);
    assert_eq!(across[0].utf16,2..6);
    assert!(matches!(literal("é").find_next(text,1,None),Err(Error::InvalidBoundary)));
}

#[test]
fn upstream_multiline_heuristic_and_zero_length_progress() {
    let text = "one\r\ntwo\r\n";
    assert!(regex(r"one\s+two").find_all(text).unwrap().matches.is_empty());
    assert_eq!(regex(r"one\ntwo").find_all(text).unwrap().matches[0].bytes,0..8);
    assert_eq!(regex("^").find_all(text).unwrap().matches.iter().map(|m| m.bytes.clone()).collect::<Vec<_>>(),vec![0..0,5..5,10..10]);
    let zero = regex("a*").find_all("a😀b").unwrap().matches;
    assert_eq!(zero.iter().map(|m|m.bytes.clone()).collect::<Vec<_>>(),vec![0..1,1..1,5..5,6..6]);
    let first=regex("^").find_next(text,0,None).unwrap().unwrap();
    assert_eq!(regex("^").find_next(text,0,Some(&first.bytes)).unwrap().unwrap().bytes,5..5);
}

// These replacement expectations adapt pinned upstream replacePattern.test.ts.
#[test]
fn regex_backreferences_numbers_literals_and_dollars() {
    let replace = |pat:&str, text:&str, template:&str| {
        regex(pat).replace_all(text,template).unwrap().apply(text).unwrap()
    };
    assert_eq!(replace("hi","hi",r"\thello\n"),"\thello\n");
    assert_eq!(replace("hi","hi",r"\\t"),r"\t");
    assert_eq!(replace("hi","hi",r"hello\x"),r"hello\x");
    assert_eq!(replace("hi","hi",r"hello\"),"hello\\");
    assert_eq!(replace("hi","hi","hello$&"),"hellohi");
    assert_eq!(replace("hi","hi","hello$01"),"hellohi1");
    assert_eq!(replace("(hi)","hi","hello$10"),"hellohi0");
    assert_eq!(replace("(hi)()()()()()()()()()","hi","hello$10"),"hello");
    assert_eq!(replace("(hi)","hi","hello$20"),"hello$20");
    assert_eq!(replace("(hi)","hi","hello$$0"),"hello$0");
    assert_eq!(replace("a(z)?","abcd","a{$1}"),"a{}bcd");
    assert_eq!(replace(r"let\s+(\w+)\s*=\s*require\('([^']+)'\)","let fs = require('fs')","import * as $1 from '$2';"),"import * as fs from 'fs';");
}
#[test]
fn regex_capture_case_operations_and_nonregex_static_replacement() {
    let text="func privateFunc(";
    let f=regex(r"func (\w+)\(");
    assert_eq!(f.replace_all(text,r"func \U$1(").unwrap().apply(text).unwrap(),"func PRIVATEFUNC(");
    assert_eq!(f.replace_all(text,r"func \u$1(").unwrap().apply(text).unwrap(),"func PrivateFunc(");
    assert_eq!(regex("(éclair)").replace_all("éclair",r"\u$1").unwrap().apply("éclair").unwrap(),"Éclair");
    assert_eq!(literal("hi").replace_all("hi",r"$0\n").unwrap().apply("hi").unwrap(),r"$0\n");
}

#[test]
fn replace_plan_merges_adjacent_edits_once_and_refuses_stale_document() {
    let text="éxx😀 x\r\n";
    let plan=literal("x").replace_all(text,"a\nb").unwrap();
    assert_eq!(plan.match_count,3);
    assert_eq!(plan.edits.len(),2);
    assert_eq!(plan.edits[0].bytes,2..4);
    assert_eq!(plan.edits[0].replacement,"a\r\nba\r\nb");
    assert_eq!(plan.apply(text).unwrap(),"éa\r\nba\r\nb😀 a\r\nb\r\n");
    assert!(matches!(plan.apply("éyy😀 x\r\n"),Err(Error::StalePlan)));
    let selection=2..3;
    let edit=literal("x").replace_one(text,&selection,"k").unwrap().unwrap();
    assert_eq!(edit.bytes,selection);
    assert_eq!(edit.replacement,"k");
    assert!(literal("x").replace_one(text,&(2..4),"k").unwrap().is_none());
    assert!(matches!(literal("x").replace_one(text,&(1..2),"k"),Err(Error::InvalidRange)));
}

#[test]
fn multiline_captures_restore_model_eol_style() {
    let text="hello\r\nworld\r\n";
    let plan=regex(r"(hello)\n(world)").replace_all(text,r"$2\n$1").unwrap();
    assert_eq!(plan.match_count,1);
    assert_eq!(plan.apply(text).unwrap(),"world\r\nhello\r\n");
}

#[test]
fn rejects_unsupported_regex_and_limits_replace_all_transaction() {
    for pattern in [r"(?<=a)b",r"(a)\1",r"(?=x)",r"["] {
        assert!(matches!(Finder::new(pattern,Options { regex:true,..Options::default() }),Err(Error::InvalidOrUnsupportedRegex(_))),"{pattern}");
    }
    let text="x".repeat(MAX_RESULTS+1);
    let results=literal("x").find_all(&text).unwrap();
    assert!(results.truncated);
    assert_eq!(results.matches.len(),MAX_RESULTS);
    assert!(matches!(literal("x").replace_all(&text,"y"),Err(Error::TooManyMatches)));
    assert!(matches!(Finder::new(&"x".repeat(MAX_PATTERN_BYTES+1),Options::default()),Err(Error::PatternTooLarge)));
    assert!(matches!(literal("x").replace_all("x",&"a".repeat(MAX_REPLACEMENT_BYTES+1)),Err(Error::ReplacementTooLarge)));
}

#[test]
fn background_count_cancellation_never_returns_partial_results() {
    use std::cell::Cell;

    let text = "x\r\n".repeat(200);
    let finder = literal("x");
    let checkpoints = Cell::new(0);
    assert!(matches!(
        finder.find_all_cancellable(&text, || {
            let next = checkpoints.get() + 1;
            checkpoints.set(next);
            next >= 12
        }),
        Err(Error::Cancelled)
    ));
    assert_eq!(checkpoints.get(), 12);
    assert!(matches!(finder.find_all_cancellable(&text, || true), Err(Error::Cancelled)));
    assert_eq!(finder.find_all_cancellable(&text, || false).unwrap().matches.len(), 200);

    // A count with no candidates still checks for cancellation between
    // repeated logical lines, not only when a match is emitted.
    let no_hits = literal("absent");
    let checks = Cell::new(0);
    assert!(matches!(no_hits.find_all_cancellable(&text, || {
        checks.set(checks.get() + 1);
        checks.get() > 20
    }), Err(Error::Cancelled)));
}
