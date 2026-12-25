use std::{io::{self,Read,Write},time::Duration};
fn main(){
    let args=std::env::args().skip(1).collect::<Vec<_>>();
    let root=std::env::current_dir().unwrap();
    if args==["--fe-owned-descendant-fixture"]{
        std::thread::sleep(Duration::from_millis(2500));
        std::fs::write(root.join("descendant-late-marker"),"fixture").unwrap();
        return;
    }
    let agent=args.windows(2).any(|a|a==["--sandbox","workspace-write"]);
    assert!(agent||args.windows(2).any(|a|a==["--sandbox","read-only"]));
    if agent{
        for option in ["sandbox_workspace_write.writable_roots=[]","sandbox_workspace_write.network_access=false","sandbox_workspace_write.exclude_slash_tmp=true","sandbox_workspace_write.exclude_tmpdir_env_var=true"]{
            assert!(args.windows(2).any(|a|a==["-c",option]));
        }
    }
    assert!(args.windows(2).any(|a|a==["--ask-for-approval","never"]));
    assert!(args.windows(2).any(|a|a[0]=="--cd"&&std::path::Path::new(&a[1])==root));
    assert!(args.contains(&"--ephemeral".into()));assert_eq!(args.last().unwrap(),"-");
    let mut prompt=String::new();io::stdin().read_to_string(&mut prompt).unwrap();
    let emit=|v:serde_json::Value|{println!("{v}");io::stdout().flush().unwrap();};
    use serde_json::json;
    emit(json!({"type":"thread.started","thread_id":"fixture"}));emit(json!({"type":"turn.started"}));
    if prompt=="hold fixture" {
        emit(json!({"type":"item.completed","item":{"id":"pid","type":"agent_message","text":format!("pid:{}",std::process::id())}}));
        std::thread::sleep(Duration::from_secs(60));
    }
    if prompt=="violate fixture"{emit(json!({"type":"item.completed","item":{"id":"x","type":"file_change","changes":[]}}));std::thread::sleep(Duration::from_secs(60));}
    if agent{
        assert!(matches!(prompt.as_str(),"write fixture"|"hold fixture"|"out-of-scope report fixture"|"descendant pipe fixture"|"descendant closed fixture"));
        if matches!(prompt.as_str(),"descendant pipe fixture"|"descendant closed fixture"){
            use std::process::{Command,Stdio};
            // Deliberate same-group harmless fixture child, never an external
            // program. In one case it keeps the JSONL pipe open; in the other
            // it closes all inherited IO so normal completion must still kill it.
            let output=if prompt=="descendant pipe fixture"{Stdio::inherit()}else{Stdio::null()};
            // The supervisor, not this intentionally exiting leader, owns
            // cleanup of this deliberately surviving same-group fixture.
            #[allow(clippy::zombie_processes)]
            let child=Command::new(std::env::current_exe().unwrap()).arg("--fe-owned-descendant-fixture")
                .stdin(Stdio::null()).stdout(output).stderr(Stdio::null()).spawn().unwrap();
            emit(json!({"type":"item.completed","item":{"id":"child","type":"agent_message","text":format!("synthetic child started {}",child.id())}}));
        }
        if prompt=="write fixture" {
            // Write only this test-created workspace fixture, never follow
            // arbitrary model-produced arguments or paths.
            std::fs::write("fixture-change.rs","// written by native fixture\n").unwrap();
            emit(json!({"type":"item.completed","item":{"id":"change","type":"file_change","changes":[{"path":"fixture-change.rs","kind":"update"}]}}));
        }
        if prompt=="out-of-scope report fixture"{
            emit(json!({"type":"item.completed","item":{"id":"change","type":"file_change","changes":[{"path":"../other","kind":"update"}]}}));
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    if prompt=="oversize fixture"{println!("{}", "x".repeat(129*1024));}
    emit(json!({"type":"item.started","item":{"id":"1","type":"command_execution","command":"synthetic read","status":"in_progress"}}));
    std::thread::sleep(Duration::from_millis(30));
    emit(json!({"type":"item.completed","item":{"id":"1","type":"command_execution","command":"synthetic read","status":"completed"}}));
    emit(json!({"type":"item.completed","item":{"id":"2","type":"agent_message","text":format!("Fixture received: {prompt}")}}));
    emit(json!({"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}));
}
