//! Deterministic test-only language server. Enabled solely by fixture-server.
use fe_lsp::{read_message, write_message, Message, Range, RequestId};
use fe_buffer::Document;
use serde_json::{json,Value};
use std::{collections::BTreeMap, io::{stdin,stdout}};
fn response(id:RequestId,result:Value)->Message{Message::Response{id:Some(id),outcome:Ok(result)}}
fn notify(method:&str,params:Value)->Message{Message::Notification{method:method.into(),params:Some(params)}}
fn main() {
    let mut reader=stdin().lock();
    let mut writer=stdout().lock();
    let mut docs=BTreeMap::<String,(i32,String)>::new();
    let mut denied=false;
    let mut initialized=false;
    let mut shutting_down=false;
    let mut delayed_hover:Option<RequestId>=None;
    let mut delayed_semantic:Option<RequestId>=None;
    while let Some(message)=read_message(&mut reader).expect("valid fixture frame") {
        match message {
            Message::Request{id,method,params} if method=="initialize"=>{
                let p=params.unwrap();
                assert_eq!(p["rootUri"],Value::Null);
                assert_eq!(p["capabilities"]["workspace"]["applyEdit"],false);
                assert_eq!(p["capabilities"]["textDocument"]["completion"]["completionItem"]["snippetSupport"],false);
                assert_eq!(p["capabilities"]["textDocument"]["hover"]["contentFormat"],json!(["plaintext"]));
                assert_eq!(p["capabilities"]["general"]["positionEncodings"],json!(["utf-16"]));
                assert_eq!(p["capabilities"]["textDocument"]["semanticTokens"]["requests"],json!({"full":true}));
                assert_eq!(p["capabilities"]["textDocument"]["semanticTokens"]["multilineTokenSupport"],false);
                assert_eq!(p["capabilities"]["textDocument"]["semanticTokens"]["overlappingTokenSupport"],false);
                // A copied fixture with a specific basename deliberately stays
                // silent; avoids process arguments and arbitrary startup scripts.
                if std::env::current_exe().unwrap().file_name().unwrap()=="fe-lsp-timeout" {continue;}
                assert_eq!(p["capabilities"]["textDocument"]["documentSymbol"]["hierarchicalDocumentSymbolSupport"],true);
                write_message(&mut writer,&response(id,json!({"capabilities":{"positionEncoding":"utf-16","semanticTokensProvider":{"full":{"delta":true},"legend":{"tokenTypes":["variable","function"],"tokenModifiers":["declaration","readonly"]}},"signatureHelpProvider":{},"renameProvider":{"prepareProvider":true},"codeActionProvider":{"codeActionKinds":["quickfix"]},"documentFormattingProvider":true,"implementationProvider":true,"typeDefinitionProvider":{},"declarationProvider":true,"referencesProvider":true,"documentSymbolProvider":true,"hoverProvider":true,"definitionProvider":true,"completionProvider":{},"textDocumentSync":{"openClose":true,"change":2}}}))).unwrap();
            }
            Message::Notification{method,..} if method=="initialized"=>{
                initialized=true;
                write_message(&mut writer,&Message::Request {
                    id:RequestId::String("denied".into()),method:"workspace/applyEdit".into(),
                    params:Some(json!({"edit":{"changes":{"file:///must-not-edit":[{"newText":"forbidden"}]}}})),
                }).unwrap();
            }
            Message::Response{id:Some(RequestId::String(id)),outcome} if id=="denied"=>{
                assert_eq!(outcome.unwrap_err().code,-32601);
                denied=true;
            }
            Message::Notification{method,params:Some(p)} if method=="textDocument/didOpen"=>{
                assert!(initialized);
                let d=&p["textDocument"];
                let uri=d["uri"].as_str().unwrap().to_string();
                let v=d["version"].as_i64().unwrap() as i32;
                let text=d["text"].as_str().unwrap().to_string();
                docs.insert(uri.clone(),(v,text));
                write_message(&mut writer,&diagnostic(&uri,v,"opened")).unwrap();
                if docs[&uri].1=="prefix\none😀\ntrailing\n"{
                    write_message(&mut writer,&notify("textDocument/publishDiagnostics",json!({"uri":uri,"version":v,"diagnostics":[
                        {"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"severity":4,"message":"Hidden hint"},
                        {"range":{"start":{"line":1,"character":3},"end":{"line":1,"character":5}},"severity":2,"message":"Emoji marker","source":"fixture","code":"M1"},
                        {"range":{"start":{"line":2,"character":1},"end":{"line":2,"character":2}},"severity":3,"message":"Second marker"}
                    ]}))).unwrap();
                }
            }
            Message::Notification{method,params:Some(p)} if method=="textDocument/didChange"=>{
                let d=&p["textDocument"];
                let uri=d["uri"].as_str().unwrap();
                let v=d["version"].as_i64().unwrap() as i32;
                let (previous,text)=docs.get(uri).expect("open document");
                assert!(v>*previous);
                let change=&p["contentChanges"][0];
                let range:Range=serde_json::from_value(change["range"].clone()).unwrap();
                let mut old=Document::from(text.as_str());
                let bytes=range.to_bytes(&old).unwrap();
                old.replace_bytes(bytes,change["text"].as_str().unwrap()).unwrap();
                if let Some(id)=delayed_hover.take(){write_message(&mut writer,&response(id,json!({"contents":"stale query"}))).unwrap();}
                if let Some(id)=delayed_semantic.take(){write_message(&mut writer,&response(id,json!({"data":[0,0,1,0,0]}))).unwrap();}
                write_message(&mut writer,&diagnostic(uri,*previous,"stale")).unwrap();
                docs.insert(uri.into(),(v,old.to_string()));
                write_message(&mut writer,&diagnostic(uri,v,"changed")).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/semanticTokens/full"=>{
                assert!(denied);
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                assert_eq!(p,json!({"textDocument":{"uri":uri}}));
                let (_,text)=docs.get(uri).expect("explicitly shared document");
                let result=match text.as_str(){
                    "😀 value\r\nnext value\n"=>json!({"data":[0,3,5,0,3,1,5,5,0,0]}),
                    "😀 name\r\nnext name\n"=>json!({"data":[0,3,4,0,3,1,5,4,0,0]}),
                    "semantic delay"=>{delayed_semantic=Some(id);continue;},
                    "semantic timeout"=>continue,
                    "semantic invalid"=>json!({"data":[0,0,1,98,0]}),
                    _=>Value::Null,
                };
                write_message(&mut writer,&response(id,result)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/hover"=>{
                assert!(denied, "client must reject server-side edits before sending query");
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                let position=p["position"]["character"].as_u64().unwrap();
                if position==1 {continue;} // deterministic no-response timeout
                if position==2 {std::process::exit(17);} // deterministic crash
                if position==3 {delayed_hover=Some(id);continue;} // old reply arrives after next edit
                let (_,text)=docs.get(uri).unwrap();
                write_message(&mut writer,&response(id,json!({"contents":text}))).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if fe_lsp::NavigationProvider::ALL.iter().any(|provider|method==provider.method())=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();assert!(denied);
                assert!(p["position"].is_object());assert_eq!(p.as_object().unwrap().len(),2);
                let (l,a,b)=if method=="textDocument/implementation"{(1,0,14)}else if method=="textDocument/typeDefinition"{(2,4,6)}else{(3,0,11)};
                let selection=json!({"start":{"line":l,"character":a},"end":{"line":l,"character":b}});
                let target=json!({"start":{"line":l,"character":0},"end":{"line":l,"character":b}});
                let mut rows=if docs.get(uri).is_some_and(|(_,s)|s=="invoke\nimplementation\nType😃\ndeclaration\n"){
                    vec![json!({"targetUri":uri,"targetRange":target,"targetSelectionRange":selection})]
                }else{vec![]};
                if method=="textDocument/declaration" && p["position"]["line"]==2{
                    rows.push(json!({"uri":"file:///unshared-other.rs","range":selection}));
                }
                write_message(&mut writer,&response(id,json!(rows))).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/formatting"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();assert!(denied);assert!(p.get("position").is_none());
                let edits=if docs.get(uri).is_some_and(|(_,s)|s=="let t=1;\r\nnext();\n"){
                    assert_eq!(p["options"],json!({"tabSize":3,"insertSpaces":false}));
                    json!([{"range":{"start":{"line":0,"character":0},"end":{"line":2,"character":0}},"newText":"let t = 1;\r\nnext();\n"}])
                }else{json!([])};
                write_message(&mut writer,&response(id,edits)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/codeAction"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();assert!(denied);
                assert!(p.get("position").is_none());assert_eq!(p["context"]["only"],json!(["quickfix"]));
                assert_eq!(p["context"]["triggerKind"],1);assert_eq!(p["context"]["diagnostics"][0]["message"],"opened");
                let rows=if docs.get(uri).is_some_and(|(_,s)|s=="teh\r\nok\n"){
                    let edit=json!({"changes":{uri:[
                        {"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}},"newText":"the"},
                        {"range":{"start":{"line":1,"character":2},"end":{"line":1,"character":2}},"newText":";"}
                    ]}});
                    json!([
                        {"title":"Run formatter command","kind":"quickfix","command":{"command":"external","title":"unavailable"},"edit":edit},
                        {"title":"Provider alternative","kind":"quickfix","disabled":{"reason":"Not available here"}},
                        {"title":"Change two files","kind":"quickfix","edit":{"changes":{uri:[],"file:///outside":[]}}},
                        {"title":"Correct spelling and punctuation","kind":"quickfix","isPreferred":true,"edit":edit}
                    ])
                }else{json!([])};
                write_message(&mut writer,&response(id,rows)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/prepareRename"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();assert!(denied);
                let val=if docs.get(uri).is_some_and(|(_,s)|s=="let old=1;\r\nold();\n") && p["position"]["line"]==0 && matches!(p["position"]["character"].as_u64(),Some(4..=7)){
                    json!({"range":{"start":{"line":0,"character":4},"end":{"line":0,"character":7}},"placeholder":"old"})
                }else{Value::Null};
                write_message(&mut writer,&response(id,val)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/rename"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();assert!(docs.contains_key(uri));
                let name=p["newName"].as_str().unwrap();
                let mut result=json!({"changes":{uri:[
                    {"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":3}},"newText":name},
                    {"range":{"start":{"line":0,"character":4},"end":{"line":0,"character":7}},"newText":name}
                ]}});
                if name=="external"{result["changes"]["file:///outside.rs"]=json!([]);}
                write_message(&mut writer,&response(id,result)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/signatureHelp"=>{
                assert!(denied);
                assert_eq!(p["context"],json!({"triggerKind":1,"isRetrigger":false}));
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                assert!(docs.contains_key(uri));
                write_message(&mut writer,&response(id,json!({"activeSignature":0,"activeParameter":0,"signatures":[
                    {"label":"draw(😀, size)","parameters":[{"label":[5,7]},{"label":[9,13],"documentation":"literal size <value>"}],"activeParameter":1},
                    {"label":"draw(radius)","parameters":[{"label":"radius","documentation":"literal radius"}]}
                ]}))).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/completion"=>{
                let pos=&p["position"];
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                assert!(docs.contains_key(uri));
                let mut payload=json!({"isIncomplete":false,"items":[
                    {"label":"abc_value","kind":6,"detail":"local","documentation":{"kind":"markdown","value":"[plain](command:ignored)"},"textEdit":{"range":{"start":{"line":0,"character":0},"end":pos},"newText":"abc_value"}},
                    {"label":"bad_command","command":{"title":"blocked","command":"workspace.action"}},
                    {"label":"snippet","insertTextFormat":2,"insertText":"snippet(${1:arg})"},
                    {"label":"extra","additionalTextEdits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"newText":"x"}]},
                    {"label":"bad_range","textEdit":{"range":{"start":{"line":99,"character":0},"end":{"line":99,"character":1}},"newText":"x"}}
                ]});
                if docs.get(uri).is_some_and(|(_,text)| text=="a😀b") {
                    payload["items"].as_array_mut().unwrap().push(json!({"label":"second","insertText":"chosen"}));
                }
                write_message(&mut writer,&response(id,payload)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/references"=>{
                let declaration=p["context"]["includeDeclaration"].as_bool().expect("typed declaration option");
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                let (_,text)=docs.get(uri).expect("explicitly shared reference target");
                assert!(p.get("position").is_some());
                let local=|line:i32,start:i32,end:i32|json!({"uri":uri,"range":{"start":{"line":line,"character":start},"end":{"line":line,"character":end}}});
                let a=local(2,4,9);let b=local(3,4,6);let other=local(1,0,5);
                let r=json!({"start":{"line":0,"character":0},"end":{"line":0,"character":1}});
                let external=json!({"uri":"file:///unshared","range":r});
                let result=match (text.lines().next(),declaration){
                    (Some("refs-pair"|"refs-fallback"),true)=>json!([a,b]),
                    (Some("refs-pair"),false)=>json!([b]),(Some("refs-fallback"),false)=>json!([other]),
                    (Some("refs-many"),true)=>serde_json::Value::Array((1..=40).map(|line|local(line,4,10)).collect()),
                    (Some("refs-mixed"),true)=>json!([a,b,external]),(Some("refs-single"),true)=>json!([a]),
                    (Some("refs-external"),true)=>json!([external]),(Some("refs-empty"),true)=>json!([]),
                    (_,true)=>json!([{"uri":uri,"range":r},external]),
                    (_,false)=>panic!("only a checked pair may be compacted"),
                };
                write_message(&mut writer,&response(id,result)).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/documentSymbol"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                assert!(docs.contains_key(uri) && p.get("position").is_none());
                let r=json!({"start":{"line":0,"character":0},"end":{"line":0,"character":3}});
                let emoji=json!({"start":{"line":0,"character":1},"end":{"line":0,"character":3}});
                write_message(&mut writer,&response(id,json!([
                    {"name":"outer","kind":5,"range":r,"selectionRange":r,"children":[
                        {"name":"inner","kind":6,"range":emoji,"selectionRange":emoji}
                    ]}
                ]))).unwrap();
            }
            Message::Request{id,method,params:Some(p)} if method=="textDocument/definition"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                let local=json!({"start":{"line":0,"character":0},"end":{"line":0,"character":2}});
                if docs.get(uri).is_some_and(|(_,text)|text.starts_with("peek-point\nalpha\nlet value = 1;\nlet 🦀 = 2;\n")){
                    let target=|l,a,b|json!({"start":{"line":l,"character":a},"end":{"line":l,"character":b}});
                    write_message(&mut writer,&response(id,json!([
                        {"targetUri":uri,"targetRange":target(2,0,14),"targetSelectionRange":target(2,4,9)},
                        {"uri":uri,"range":target(3,4,6)},
                        {"uri":"file:///not-shared.rs","range":target(0,0,1)}
                    ]))).unwrap();continue;
                }
                if p["position"]["character"]==0 && docs.get(uri).is_some_and(|(_,text)|text=="a😀b") {
                    let name=json!({"start":{"line":0,"character":1},"end":{"line":0,"character":3}});
                    write_message(&mut writer,&response(id,json!([{"uri":uri,"range":name}]))).unwrap();
                    continue;
                }
                let payload=json!([
                    {"uri":uri,"range":local},
                    {"uri":"https://example.invalid/external","range":local},
                    {"uri":"file:///outside/not-shared","range":local},
                    {"targetUri":uri,"targetRange":local,"targetSelectionRange":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}}},
                    {"uri":uri,"range":{"start":{"line":99,"character":0},"end":{"line":99,"character":1}}}
                ]);
                write_message(&mut writer,&response(id,payload)).unwrap();
            }
            Message::Notification{method,params:Some(p)} if method=="textDocument/didClose"=>{
                let uri=p["textDocument"]["uri"].as_str().unwrap();
                let (v,_)=docs.remove(uri).unwrap();
                write_message(&mut writer,&diagnostic(uri,v,"closed")).unwrap();
            }
            Message::Notification{method,..} if method=="$/cancelRequest"=>{}
            Message::Request{id,method,..} if method=="shutdown"=>{
                shutting_down=true;
                write_message(&mut writer,&response(id,Value::Null)).unwrap();
            }
            Message::Notification{method,..} if method=="exit"=>{
                assert!(shutting_down);
                break;
            }
            _=>panic!("Unexpected fixture request"),
        }
    }
}
fn diagnostic(uri:&str,version:i32,message:&str)->Message {
    notify("textDocument/publishDiagnostics",json!({"uri":uri,"version":version,"diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"severity":2,"message":message}]}))
}
