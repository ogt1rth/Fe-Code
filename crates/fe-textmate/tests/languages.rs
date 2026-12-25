use fe_textmate::{Engine, Highlight};
use std::path::Path;

// Independently authored snippets, not copied from upstream examples. Each
// checks real token output, byte coverage, and a specific non-root scope.
const FIXTURES:&[(&str,&str)]=&[
("bat","@echo off\nREM hello\nset value=5\n"),
("bibtex","@article{sample,\n title = {Hello}\n}\n"),
("c","/* comment */\nint main(void) { return 1; }\n"),
("chatagent","---\nname: Sample\n---\n# Agent\n"),
("clojure","(defn foo [x] (+ x 1)) ; hello\n"),
("coffeescript","# comment\nfoo = (x) -> x + 1\n"),
("cpp","// comment\nint main() { return 2; }\n"),
("cpp_embedded_latex","int x = 2;\n"),
("csharp","// comment\npublic class Hello { string S = \"hey\"; }\n"),
("css","/* comment */\n.demo { color: red; margin: 2px; }\n"),
("cuda-cpp","// comment\n__global__ void hello() { int v = 42; }\n"),
("dart","// comment\nvoid main() { print('hi'); }\n"),
("diff","diff --git a/file b/file\n@@ -1 +1 @@\n-old\n+new\n"),
("dockercompose","services:\n  web:\n    image: nginx:latest\n"),
("dockerfile","# comment\nFROM alpine:latest\nRUN echo hi\n"),
("dotenv","# comment\nAPP_MODE=development\n"),
("fsharp","// comment\nlet square x = x * x\n"),
("git-commit","Add new feature\n\n# Please enter the commit message\n"),
("git-rebase","pick 123abcd Add test\n# comment\n"),
("go","// comment\npackage main\nvar x int = 2\n"),
("groovy","// comment\ndef x = 'hello'\n"),
("handlebars","<div>{{#if ready}}hello{{/if}}</div>\n"),
("hlsl","// comment\nfloat4 main() : SV_Target { return 1; }\n"),
("html","<!-- comment -->\n<div id=\"hello\">Text</div>\n"),
("ignore","# comment\n*.tmp\n!keep.tmp\n"),
("ini","; comment\n[section]\nkey=value\n"),
("instructions","---\napplyTo: '**'\n---\n# Guidance\n"),
("jade","// comment\ndiv.container Hello\n"),
("java","// comment\npublic class Hello {}\n"),
("javascript","// comment\nconst value = 'hi';\n"),
("javascriptreact","// comment\nconst x = <div>Hello</div>;\n"),
("json","{\"alpha\": 17, \"beta\": true}\n"),
("jsonc","// comment\n{\"alpha\": 17}\n"),
("jsonl","{\"alpha\": 17}\n{\"beta\": true}\n"),
("julia","# comment\nfunction f(x)\n  x + 1\nend\n"),
("latex","% comment\n\\section{Hello}\n"),
("less","// comment\n@color: #123456;\n.foo { color: @color; }\n"),
("log","2026-01-01 10:20:30 ERROR Example message\n"),
("lua","-- comment\nlocal x = 'hello'\n"),
("makefile","# comment\nall:\n\techo hello\n"),
("markdown","# Heading\n**bold** and `code`\n"),
("markdown-math","$x^2 + y^2$\n"),
("markdown_latex_combined","# Heading\n$E=mc^2$\n"),
("objective-c","// comment\n@interface Hello : NSObject\n@end\n"),
("objective-cpp","// comment\n@interface Hello : NSObject\n@end\n"),
("perl","# comment\nmy $x = 'hi';\n"),
("php","<?php // comment\n$x = 'hi';\n?>\n"),
("powershell","# comment\n$x = 'hi'\nWrite-Output $x\n"),
("prompt","---\nname: Sample\n---\n# Prompt\n"),
("properties","# comment\nkey=value\n"),
("python","# comment\ndef f(x):\n    return 'hi'\n"),
("r","# comment\nx <- 'hello'\n"),
("raku","# comment\nmy $x = 'hi';\n"),
("razor","@* comment *@\n<h1>@Model.Name</h1>\n"),
("restructuredtext","Title\n=====\n**bold** and ``code``\n"),
("ruby","# comment\ndef f\n  'hi'\nend\n"),
("rust","// comment\nfn main() { let x = 1; }\n"),
("scss","// comment\n$color: #123456; .foo { color: $color; }\n"),
("search-result","./file.txt:\n  1: example\n"),
("shaderlab","// comment\nShader \"Test\" { SubShader {} }\n"),
("shellscript","# comment\nif true; then echo 'hi'; fi\n"),
("skill","---\nname: Sample\n---\n# Skill\n"),
("snippets","{\"Example\":{\"prefix\":\"hi\",\"body\":\"hello\"}}\n"),
("sql","-- comment\nSELECT id FROM thing WHERE id = 1;\n"),
("swift","// comment\nlet name: String = \"hi\"\n"),
("tex","% comment\n\\textbf{Hi}\n"),
("typescript","// comment\nlet x: number = 42;\n"),
("typescriptreact","// comment\nconst x = <div>Hello</div>;\n"),
("vb","' comment\nDim name As String = \"hi\"\n"),
("xml","<!-- comment -->\n<item name=\"hello\"/>\n"),
("xsl","<!-- comment -->\n<xsl:template match=\"/\">Hello</xsl:template>\n"),
("yaml","# comment\nkey: true\nitems: [one, two]\n"),
];
fn assert_coverage(text:&str,res:&Highlight){
    let mut cursor=0;
    for token in &res.tokens {
        assert_eq!(token.range.start,cursor);
        assert!(token.range.end>token.range.start);
        assert!(text.is_char_boundary(token.range.start)&&text.is_char_boundary(token.range.end));
        cursor=token.range.end;
    }
    assert_eq!(cursor,text.len());
}

#[test]
fn every_contributed_language_has_real_fixture(){
    let mut engine=Engine::bundled().unwrap();
    assert_eq!(engine.grammar_count(),84);
    let available=engine.languages().filter(|v|v.scope.is_some()).map(|v|v.id.clone()).collect::<Vec<_>>();
    assert_eq!(available.len(),72);
    assert_eq!(FIXTURES.len(),72);
    let mut failed=Vec::new();
    for &(language,text) in FIXTURES {
        let result=engine.highlight(language,text);
        assert_coverage(text,&result);
        let semantic_scope=result.tokens.iter().flat_map(|t|t.scopes.iter().skip(1)).find(|s|!s.starts_with("meta.")&&!s.starts_with("source.")&&!s.starts_with("text."));
        let scopes=result.tokens.iter().flat_map(|t|t.scopes.iter().skip(1)).take(5).cloned().collect::<Vec<_>>();
        println!("{language:24} semantic={semantic_scope:?} warnings={} limit={:?} searches={} captures={} scopes={scopes:?}",result.warnings.len(),result.limited,result.searches,result.capture_runs);
        #[cfg(feature="native-onig")] for warning in &result.warnings { println!("WARN {language}: {warning}"); }
        if semantic_scope.is_none()||result.limited.is_some(){println!("  FAILED warnings={:?}",result.warnings);failed.push(language);}
    }
    assert!(failed.is_empty(),"unusable language fixtures: {failed:?}");
}
#[test]
fn official_association_cases_and_unavailable_ids(){
    let engine=Engine::bundled().unwrap();
    let detect=|path:&str|engine.language_for(Path::new(path),None).map(|l|l.id.as_str());
    assert_eq!(detect("some/tsconfig.json"),Some("jsonc"));
    assert_eq!(detect("/tmp/Dockerfile"),Some("dockerfile"));
    assert_eq!(detect("/tmp/foo.prompt.md"),Some("prompt"));
    assert_eq!(detect("/tmp/styles.scss"),Some("scss"));
    assert_eq!(detect("/tmp/Makefile"),Some("makefile"));
    assert_eq!(detect("/tmp/SKILL.md"),Some("skill"));
    let no_grammar=engine.languages().filter(|l|l.scope.is_none()).map(|l|l.id.as_str()).collect::<Vec<_>>();
    assert_eq!(no_grammar,vec!["jsx-tags","juliamarkdown","plaintext"]);
    assert_eq!(detect("notes.txt"),Some("plaintext"));
}
#[test]
fn multiline_and_utf8_coverage_and_limits(){
    let mut engine=Engine::bundled().unwrap();
    let text="/* α\nsecond line */\nfn main() { let π = 1; }\n";
    let result=engine.highlight("rust",text);
    assert_coverage(text,&result);
    assert!(result.tokens.iter().any(|t|text[t.range.clone()].contains("second")&&t.scopes.iter().any(|s|s.starts_with("comment."))));
    let huge="a".repeat(fe_textmate::MAX_LINE_BYTES+1);
    let result=engine.highlight("rust",&huge);
    assert_coverage(&huge,&result);
    assert!(result.limited.is_some());
}

// Exact marker/scope regressions, not merely the presence of a non-root
// token. Native Oniguruma is the higher-fidelity compatibility backend.
#[cfg(feature="native-onig")]
const EXPECTED:&[(&str,&str,&str)]=&[
("bat","echo","keyword.command.batchfile"),
("bibtex","article","keyword.other.entry-type.bibtex"),
("c","return","keyword.control.c"),
("chatagent","Agent","entity.name.section.markdown"),
("clojure","defn","keyword.control.clojure"),
("coffeescript","foo","entity.name.function.coffee"),
("cpp","return","keyword.control.return.cpp"),
("cpp_embedded_latex","int","storage.type.built-in.primitive.cpp"),
("csharp","Hello","entity.name.type.class.cs"),
("css","color","support.type.property-name.css"),
("cuda-cpp","__global__","storage.modifier."),
("dart","'hi'","string.interpolated.single.dart"),
("diff","new","markup.inserted.diff"),
("dockercompose","services","entity.name.tag.yaml"),
("dockerfile","FROM","keyword.other.special-method.dockerfile"),
("dotenv","development","property.value.dotenv"),
("fsharp","let","keyword.fsharp"),
("git-commit","Please enter","comment.line.number-sign.git-commit"),
("git-rebase","pick","support.function.git-rebase"),
("go","package","keyword.package.go"),
("groovy","def","storage.type.def.groovy"),
("handlebars","#if","keyword.control"),
("hlsl","float4","storage.type.basic.hlsl"),
("html","div","entity.name.tag.html"),
("ignore","comment","comment.line.number-sign.ignore"),
("ini","section","entity.name.section.group-title.ini"),
("instructions","Guidance","entity.name.section.markdown"),
("jade","div","entity.name.tag.pug"),
("java","Hello","entity.name.type.class.java"),
("javascript","const","storage.type.js"),
("javascriptreact","div","entity.name.tag.js.jsx"),
("json","alpha","support.type.property-name.json"),
("jsonc","alpha","support.type.property-name.json.comments"),
("jsonl","alpha","support.type.property-name.json.lines"),
("julia","function","keyword.other.julia"),
("latex","section","support.function.section.latex"),
("less","123456","constant.other.color.rgb-value.less"),
("log","ERROR","log.error"),
("lua","local","keyword.local.lua"),
("makefile","comment","comment.line.number-sign.makefile"),
("markdown","bold","markup.bold.markdown"),
("markdown-math","2","constant.numeric.math.tex"),
("markdown_latex_combined","2","constant.numeric.math.tex"),
("objective-c","Hello","entity.name.type.objc"),
("objective-cpp","Hello","entity.name.type.objcpp"),
("perl","my","storage.modifier.perl"),
("php","hi","string.quoted.single.php"),
("powershell","hi","string.quoted.single.powershell"),
("prompt","Prompt","entity.name.section.markdown"),
("properties","key","keyword.other.definition.ini"),
("python","def","storage.type.function.python"),
("r","<-","keyword.operator.assignment.r"),
("raku","$x","variable.other.identifier.perl.6"),
("razor","Model","variable.other.object.cs"),
("restructuredtext","**bold**","markup.bold"),
("ruby","def","keyword.control.def.ruby"),
("rust","fn","keyword.other.fn.rust"),
("scss","$color","variable.scss"),
("search-result","file.txt","string"),
("shaderlab","Shader","storage.type.structure.shaderlab"),
("shellscript","then","keyword.control.then.shell"),
("skill","Skill","entity.name.section.markdown"),
("snippets","Example","support.type.property-name.json.comments.snippets"),
("sql","SELECT","keyword.other.DML.sql"),
("swift","String","support.type.swift"),
("tex","textbf","support.function.general.tex"),
("typescript","number","support.type.primitive.ts"),
("typescriptreact","div","entity.name.tag.tsx"),
("vb","Dim","storage.type.asp"),
("xml","item","entity.name.tag.localname.xml"),
("xsl","template","entity.name.tag.localname.xml"),
("yaml","true","constant.language.boolean.yaml"),
];
#[cfg(feature="native-onig")]
#[test]
fn exact_content_scope_regressions_all_native_languages(){
    let mut engine = Engine::bundled().unwrap();
    assert_eq!(engine.loaded_grammar_count(),0);
    assert_eq!(EXPECTED.len(),72);
    let mut failures=Vec::new();
    for &(language,marker,scope) in EXPECTED {
        let text=FIXTURES.iter().find(|(id,_)|*id==language).unwrap().1;
        let result=engine.highlight(language,text);
        assert_coverage(text,&result);
        if result.limited.is_some() || !result.tokens.iter().any(|token|
            text[token.range.clone()].contains(marker) && token.scopes.iter().any(|name|name.starts_with(scope))
        ){
            failures.push((language,marker,scope));
        }
    }
    assert!(failures.is_empty(),"exact content/scope regressions: {failures:?}");
}

#[cfg(feature="native-onig")]
#[test]
fn valid_yaml_keys_and_values_not_invalid(){
    let mut engine=Engine::bundled().unwrap();
    let source="services:\n  web:\n    image: nginx:latest\n";
    for language in ["yaml","dockercompose"]{
        let result=engine.highlight(language,source);
        assert!(result.limited.is_none());
        assert!(result.warnings.is_empty(),"{:?}",result.warnings);
        for key in ["services","web","image"]{
            assert!(result.tokens.iter().any(|t|source[t.range.clone()].contains(key)
                &&t.scopes.iter().any(|s|s=="entity.name.tag.yaml")), "{language}:{key}");
        }
        assert!(result.tokens.iter().any(|t|source[t.range.clone()].contains("nginx:latest")
            &&t.scopes.iter().any(|s|s.starts_with("string.unquoted.plain"))));
        assert!(!result.tokens.iter().flat_map(|t|&t.scopes).any(|s|s.starts_with("invalid.")));
    }
}

#[cfg(not(feature="native-onig"))]
#[test]
fn unsupported_yaml_regex_is_diagnosed_in_portable_backend(){
    let mut engine=Engine::bundled().unwrap();
    let result=engine.highlight("dockercompose","services:\n  web:\n    image: nginx:latest\n");
    assert!(result.warnings.iter().any(|w|w.contains("unsupported regex")));
    assert!(!result.tokens.iter().flat_map(|t|&t.scopes).any(|s|s.starts_with("invalid.")));
}

#[test]
fn cooperative_timeout_preserves_coverage(){
    let mut engine=Engine::bundled().unwrap();
    let text="fn test() { let x = 1; }";
    let result=engine.highlight_with_timeout("rust",text,std::time::Duration::ZERO);
    assert_coverage(text,&result);
    assert!(result.limited.as_deref().is_some_and(|message|message.contains("time budget")));
}

#[cfg(feature="native-onig")]
#[test]
fn pinned_heading_and_dotenv_retokenization_give_precise_child_tokens(){
    let mut engine=Engine::bundled().unwrap();
    let markdown="# Heading **bold**\n";
    let result=engine.highlight("markdown",markdown);
    assert_coverage(markdown,&result);
    assert!(result.capture_runs>=2);
    assert!(result.warnings.is_empty(),"{:?}",result.warnings);
    for (marker,expected) in [("#","punctuation.definition.heading.markdown"),("Heading","entity.name.section.markdown"),("bold","markup.bold.markdown")] {
        assert!(result.tokens.iter().any(|token|markdown[token.range.clone()].contains(marker)&&token.scopes.iter().any(|scope|scope==expected)),"marker {marker}, expected {expected}");
    }
    let dotenv="# note\nAPP_MODE=development\n";
    let result=engine.highlight("dotenv",dotenv);
    assert_coverage(dotenv,&result);
    assert!(result.capture_runs>0);
    assert!(result.warnings.is_empty(),"{:?}",result.warnings);
    assert!(result.tokens.iter().any(|token|&dotenv[token.range.clone()]=="APP_MODE"&&token.scopes.iter().any(|scope|scope=="variable.key.dotenv")));
    assert!(result.tokens.iter().any(|token|&dotenv[token.range.clone()]=="development"&&token.scopes.iter().any(|scope|scope=="property.value.dotenv")));
}
