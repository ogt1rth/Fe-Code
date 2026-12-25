use fe_snippets::*;

#[test]
fn catalog_jsonc_scope_prefix_group_and_default_scope() {
    let source=r#"{
        // direct and one-level grouped snippet records
        "Print": {"prefix":["println","pl"],"scope":"rust, typescript", "body":["println!(\"$1\");","$0"], "description":["Line one","Line two"],},
        "Group": {
            "Global": {"prefix":"go","body":"global$0"},
            "Comment": {"prefix":"co","scope":"rust.comment","body":"// $1"},
            "File Template": {"prefix":"ft","isFileTemplate":true,"body":"$0"}
        },
    }"#;
    let catalog=Catalog::parse_jsonc(source,None).unwrap();
    assert!(catalog.issues.is_empty(),"{:?}",catalog.issues);
    assert_eq!(catalog.snippets.len(),4);
    let hit=catalog.suggest("rust","PL");
    assert_eq!(hit[0].prefix,"pl");
    assert!(hit[0].exact_prefix);
    assert_eq!(catalog.snippets[hit[0].snippet_index].description.as_deref(),Some("Line one\nLine two"));
    assert!(catalog.suggest("python","pl").is_empty());
    assert!(catalog.suggest("rust.comment","co").iter().any(|h|h.prefix=="co"));
    assert!(catalog.suggest("rust.other","co").is_empty());
    assert!(catalog.suggest("python","go").iter().any(|h|h.prefix=="go"));
    assert!(catalog.suggest("rust","ft").is_empty());
    assert_eq!(catalog.suggest_file_templates("rust","ft").len(),1);
    let scoped=Catalog::parse_jsonc(source,Some(&["python"])).unwrap();
    assert!(scoped.suggest("rust","pl").is_empty());
    assert!(!scoped.suggest("python","pl").is_empty());
}

#[test]
fn unsupported_catalog_entries_are_not_suggested() {
    let source=r#"{
        "Safe":{"prefix":"safe","body":"value ${1:ok}"},
        "Secrets":{"prefix":"unsafe","body":"$CLIPBOARD"},
        "Command":{"prefix":"cmd","body":"${TM_SELECTED_TEXT}"},
        "Scope":{"prefix":"scope","include":"**/*.rs","body":"text"},
        "Malformed":{"prefix":"broken","body":"${1:missing"},
        "Regex":{"prefix":"trans","body":"${1/foo/bar/}"}
    }"#;
    let catalog=Catalog::parse_jsonc(source,None).unwrap();
    assert_eq!(catalog.snippets.len(),1);
    assert_eq!(catalog.issues.len(),5);
    assert!(catalog.suggest("rust","unsafe").is_empty());
    assert_eq!(catalog.suggest("rust","safe").len(),1);
    assert!(matches!(Catalog::parse_jsonc("[1,2]",None),Err(Error::InvalidCatalog(_))));
}


// Adapted from Code OSS snippetParser.test.ts repeated placeholder regressions.
#[test]
fn first_nonempty_placeholder_default_inherits_for_all_mirrors() {
    for body in [
        "${1:foo}-abc-$1",
        "${1:foo}-abc-${1}",
        "${1:foo}-abc-${1:bar}",
        "${1}-abc-${1:foo}",
    ] {
        let expansion=expand(body).unwrap();
        assert_eq!(expansion.text,"foo-abc-foo");
        assert_eq!(expansion.tabstops.len(),2);
        assert_eq!(expansion.tabstops[0].index,1);
        assert_eq!(expansion.tabstops[0].ranges.iter().map(|span|span.bytes.clone()).collect::<Vec<_>>(),vec![0..3,8..11]);
        assert_eq!(expansion.tabstops[1].index,0);
        assert_eq!(expansion.tabstops[1].ranges[0].bytes,11..11);
    }
}
#[test]
fn nested_placeholders_and_numeric_order_then_final() {
    let expansion=expand("X${10:A${2:😀}B}Y-$10-$2 $0").unwrap();
    assert_eq!(expansion.text,"XA😀BY-A😀B-😀 ");
    assert_eq!(expansion.tabstops.iter().map(|s|s.index).collect::<Vec<_>>(),vec![2,10,0]);
    assert_eq!(expansion.tabstops[0].ranges.len(),3);
    let mut session=TabstopSession::new(expansion.tabstops.clone());
    assert_eq!(session.current().unwrap().index,2);
    assert_eq!(session.advance().unwrap().index,10);
    assert_eq!(session.previous().unwrap().index,2);
    assert_eq!(session.advance().unwrap().index,10);
    assert_eq!(session.advance().unwrap().index,0);
    assert!(session.advance().is_none());
}
#[test]
fn choices_escapes_and_explicit_final() {
    let expansion=expand(r"console.log(${1|not\, not, five,a\|b,slash\\path|}); \$1 \} \\ $0").unwrap();
    assert_eq!(expansion.text,"console.log(not, not); $1 } \\ ");
    assert_eq!(expansion.tabstops[0].choices,vec!["not, not"," five","a|b","slash\\path"]);
    let first=&expansion.tabstops[0].ranges[0];
    assert_eq!(&expansion.text[first.bytes.clone()],"not, not");
    let terminal=&expansion.tabstops[1].ranges[0];
    assert_eq!(terminal.bytes.start,expansion.text.len());
    assert_eq!(terminal.bytes.start,terminal.bytes.end);
    assert_eq!(expand(r"literal\n\q").unwrap().text,r"literal\n\q");
    assert_eq!(expand("price $ and {text}").unwrap().text,"price $ and {text}");
}

#[test]
fn safe_inert_insert_plan_maps_unicode_and_crlf() {
    let doc="😀a\r\nreplace\r\nend";
    let range=7..14;
    assert_eq!(&doc[range.clone()],"replace");
    let expansion=expand("${1:猫😀}\n$1$0").unwrap();
    let original=expansion.text.clone();
    let plan=expansion.plan_insert(doc,range.clone()).unwrap();
    assert_eq!(plan.range,range);
    assert_eq!(plan.text,"猫😀\r\n猫😀");
    // first placeholder starts after emoji+a+CRLF: five UTF-16 units and four scalars
    let first=&plan.tabstops[0].ranges[0];
    assert_eq!(first.bytes,7..14);
    assert_eq!(first.chars,4..6);
    assert_eq!(first.utf16,5..8);
    let second=&plan.tabstops[0].ranges[1];
    assert_eq!(second.bytes,16..23);
    assert_eq!(second.chars,8..10);
    assert_eq!(second.utf16,10..13);
    assert_eq!(plan.tabstops[1].ranges[0].bytes,23..23);
    assert_eq!(expansion.text,original);
    assert!(matches!(expansion.plan_insert(doc,1..1),Err(Error::InvalidRange)));
    assert!(matches!(expansion.plan_insert(doc,6..6),Err(Error::InvalidRange)));
}

#[test]
fn rejects_dynamic_unsafe_or_exhausting_constructs() {
    assert!(matches!(expand("$TM_FILENAME"),Err(Error::UnsupportedVariable(_))));
    assert!(matches!(expand("${CLIPBOARD:default}"),Err(Error::UnsupportedVariable(_))));
    assert!(matches!(expand("${1/foo/bar/}"),Err(Error::UnsupportedTransform)));
    assert!(matches!(expand("${1:${1}}"),Err(Error::RecursivePlaceholder(1))));
    assert!(matches!(expand("${1:$2}${2:$1}"),Err(Error::RecursivePlaceholder(_))));
    assert!(matches!(expand("${999999999999999999}"),Err(Error::IndexLimit)));
    assert!(matches!(expand("${1:unterminated"),Err(Error::Malformed{..})));
    assert!(matches!(expand("${0|a,b|}"),Err(Error::Malformed{..})));
    let expanded="a".repeat(MAX_TEMPLATE_BYTES+1);
    assert!(matches!(expand(&expanded),Err(Error::TemplateTooLarge)));
    let huge_occurrences="$1".repeat(MAX_OCCURRENCES+1);
    assert!(matches!(expand(&huge_occurrences),Err(Error::OccurrenceLimit)));
    let nesting=format!("{}x{}","${1:".repeat(MAX_DEPTH+1),"}".repeat(MAX_DEPTH+1));
    assert!(matches!(expand(&nesting),Err(Error::DepthLimit)));
}

#[test]
fn tabstop_range_validation_prevents_out_of_document_insertions() {
    let expansion=expand("$0").unwrap();
    assert!(matches!(expansion.plan_insert("abc",5..5),Err(Error::InvalidRange)));
    let mut forged=expansion.clone();
    forged.tabstops[0].ranges[0].chars=usize::MAX..usize::MAX;
    let actual=forged.plan_insert("abc",1..1).unwrap();
    assert_eq!(actual.tabstops[0].ranges[0].chars,1..1);
    forged.tabstops[0].ranges[0].bytes=1..2;
    assert!(matches!(forged.plan_insert("abc",1..1),Err(Error::InvalidRange)));
}

#[test]
fn actual_bundled_code_oss_catalog_contains_usable_normal_snippets() {
    let catalog=Catalog::bundled().unwrap();
    assert!(catalog.snippets.len()>20);
    let js=catalog.suggest("javascript","import");
    let first=&catalog.snippets[js[0].snippet_index];
    assert_eq!(first.name,"Import Statement");
    assert!(first.expand().unwrap().text.contains("import"));
    let swift=catalog.suggest("swift","print");
    assert!(swift.iter().any(|entry|entry.prefix=="print"));
    let markdown=catalog.suggest("markdown","unordered list");
    assert!(markdown.iter().any(|entry|entry.prefix=="unordered list"));
    assert!(catalog.suggest("rust","import").is_empty());
    assert!(catalog.suggest("html","").is_empty());
    assert!(!catalog.suggest_file_templates("html","").is_empty());
    assert!(!catalog.issues.is_empty()); // source variables intentionally unsupported
    eprintln!("{} supported entries, {} excluded source entries",catalog.snippets.len(),catalog.issues.len());
}

#[test]
fn all_pinned_desktop_snippet_catalog_language_ids_are_available_or_diagnosed() {
    let catalog=Catalog::bundled().unwrap();
    let ids=["bat","c","coffeescript","cpp","csharp","fsharp","groovy","html","java",
        "javascript","javascriptreact","markdown","php","swift","typescript","typescriptreact","vb"];
    for language in ids {
        assert!(catalog.snippets.iter().any(|s|s.matches_language(language)), "no supported catalog entry for {language}");
    }
    assert!(!catalog.snippets.iter().any(|s|s.matches_language("rust")));
    assert!(catalog.snippets.iter().all(|s|!s.scopes.is_empty() && s.scopes.iter().all(|id|ids.contains(&id.as_str()))));
    assert!(catalog.snippets.len()+catalog.issues.len()>=180);
    // Upstream PHP class uses a filename variable. The catalog must diagnose
    // this rather than accessing a filename or silently supplying a default.
    assert!(catalog.issues.iter().any(|i|i.name.starts_with("php: ") && i.reason.contains("TM_FILENAME_BASE")));
    assert!(!catalog.suggest("php","class").iter().any(|hit|
        hit.prefix=="class" && catalog.snippets[hit.snippet_index].name=="class …"));
    println!("expanded desktop catalog: {} supported entries; {} rejected entries",catalog.snippets.len(),catalog.issues.len());
}

#[test]
fn newly_bundled_language_catalogs_expand_exact_source_examples() {
    let catalog=Catalog::bundled().unwrap();
    let expected=[
        ("bat","#region","::#region"),
        ("coffeescript","#region","#region"),
        ("csharp","#region","#region "),
        ("fsharp","#region","//#region "),
        ("java","#region","//#region"),
        ("groovy","pl","println "),
        ("php","array","$arrayName = array();"),
        ("vb","fori","For i As Integer = Lower To Upper\n\t\nNext i"),
    ];
    for (language,prefix,rendered) in expected {
        let picks=catalog.suggest(language,prefix);
        let hit=picks.iter().find(|p|p.exact_prefix && p.prefix==prefix).unwrap_or_else(||panic!("missing {language} {prefix}"));
        let snippet=&catalog.snippets[hit.snippet_index];
        assert!(snippet.matches_language(language));
        assert!(!snippet.matches_language("rust"));
        let expansion=snippet.expand().unwrap();
        assert_eq!(expansion.text,rendered,"wrong expansion for {language} {prefix}");
        // Actual insertion planning preserves an existing CRLF document while
        // source tabstops stay at valid UTF-8 boundaries.
        let plan=expansion.plan_insert("head\r\ntail\r\n",6..6).unwrap();
        assert_eq!(plan.text,rendered.replace('\n',"\r\n"));
    }
}
