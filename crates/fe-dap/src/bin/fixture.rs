//! Controlled synthetic DAP adapter, feature-gated and never in normal
//! release. No file reads, child processes, actual debug targets or IO apart
//! from stdio. Mode chosen only by fixed synthetic adapterID.
use fe_dap::{read_message, write_message, Message};
use serde_json::{json, Value};
use std::{
    io::{self, BufReader, Write},
    thread,
    time::Duration,
};

struct Fixture<W> {
    out: W,
    seq: u32,
    mode: String,
}
impl<W: Write> Fixture<W> {
    fn next(&mut self) -> u32 {
        let s = self.seq;
        self.seq += 1;
        s
    }
    fn send(&mut self, m: &Message) -> Result<(), Box<dyn std::error::Error>> {
        // Deliberately fragment a real framed message to exercise partial
        // nonblocking reads instead of relying on pipe packet boundaries.
        let mut bytes = vec![];
        write_message(&mut bytes, m)?;
        for chunk in bytes.chunks(17) {
            self.out.write_all(chunk)?;
            self.out.flush()?;
        }
        Ok(())
    }
    fn response(
        &mut self,
        request: u32,
        command: &str,
        body: Option<Value>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let seq = self.next();
        self.send(&Message::Response {
            seq,
            request_seq: request,
            command: command.into(),
            success: true,
            message: None,
            body,
        })
    }
    fn event(
        &mut self,
        event: &str,
        body: Option<Value>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let seq = self.next();
        self.send(&Message::Event {
            seq,
            event: event.into(),
            body,
        })
    }
}
fn stall() {
    thread::sleep(Duration::from_secs(30));
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut reader = BufReader::new(io::stdin().lock());
    let mut f = Fixture {
        out: io::stdout().lock(),
        seq: 1,
        mode: String::new(),
    };
    let Some(Message::Request {
        seq,
        command,
        arguments: Some(init),
    }) = read_message(&mut reader)?
    else {
        return Err("expected initialize".into());
    };
    if command != "initialize"
        || init.get("supportsRunInTerminalRequest") != Some(&json!(false))
        || init.get("supportsStartDebuggingRequest") != Some(&json!(false))
    {
        return Err("fixture requires restricted initialization".into());
    }
    f.mode = init
        .get("adapterID")
        .and_then(Value::as_str)
        .ok_or("missing fixture mode")?
        .to_owned();
    match f.mode.as_str() {
        "stall-init" => {
            stall();
            return Ok(());
        }
        "crash" => std::process::exit(23),
        "bad-frame" => {
            f.out.write_all(b"Content-Length: -20\r\n\r\nnot-json")?;
            f.out.flush()?;
            stall();
            return Ok(());
        }
        "fixture" | "stall-request" | "ignore-disconnect" | "flood" | "reverse"
        | "awaiting-target" | "inspection-only" | "launch-target" | "output-exit"
        | "output-terminated-first" | "output-no-termination" => {}
        _ => return Err("unknown fixture mode".into()),
    }
    // Prove neutral cwd / no user shell env without disclosing real values.
    let cwd = std::env::current_dir()?;
    let tmp = std::env::var_os("TMPDIR").ok_or("missing scratch TMPDIR")?;
    if cwd.canonicalize()? != std::path::Path::new(&tmp).canonicalize()?
        || std::env::var_os("HOME").is_some()
        || std::env::var_os("PATH").is_some()
    {
        return Err("fixture not isolated from ambient cwd/environment".into());
    }
    f.response(seq,"initialize",Some(json!({"supportsConfigurationDoneRequest":true,"supportsSingleThreadExecutionRequests":true,"supportTerminateDebuggee":true})))?;
    let output_trial = f.mode.starts_with("output-");
    let delayed_launch = f.mode == "launch-target" || output_trial;
    if f.mode != "awaiting-target" && !delayed_launch {
        f.event("initialized", None)?;
    }
    if f.mode == "flood" {
        for _ in 0..128 {
            f.event(
                "stopped",
                Some(json!({"reason":"fixture-flood","threadId":1,"allThreadsStopped":true})),
            )?;
        }
        stall();
        return Ok(());
    }
    let mut source: Option<String> = None;
    let mut reverse_pending = None;
    let mut launch_request = None;
    let mut target_reviewed = false;
    while let Some(message) = read_message(&mut reader)? {
        match message {
            Message::Request {
                seq,
                command,
                arguments,
            } => {
                let args = arguments.unwrap_or_else(|| json!({}));
                match command.as_str(){
                    "launch" => {
                        if target_reviewed || f.mode == "inspection-only" {
                            return Err("fixture refuses duplicate or unreviewed-mode launch".into());
                        }
                        if args.as_object().is_none_or(|v| v.keys().any(|k| !matches!(k.as_str(),"program"|"cwd"|"args"|"stopOnEntry"|"noDebug")))
                            || args.get("stopOnEntry") != Some(&json!(true))
                            || args.get("noDebug") != Some(&json!(false))
                            || !args.get("program").and_then(Value::as_str).is_some_and(|s| std::path::Path::new(s).is_absolute())
                            || !args.get("cwd").and_then(Value::as_str).is_some_and(|s| std::path::Path::new(s).is_absolute())
                            || !args.get("args").and_then(Value::as_array).is_some_and(|a| a.iter().all(Value::is_string))
                        { return Err("unexpected local target request".into()); }
                        target_reviewed = true;
                        if delayed_launch {
                            launch_request = Some(seq);
                            f.event("initialized",None)?;
                        } else { f.response(seq,&command,None)?; }
                    }
                    "configurationDone"=>{
                        if !target_reviewed || f.mode == "inspection-only" { return Err("fixture refuses unreviewed configurationDone".into()); }
                        if delayed_launch {
                            f.event("stopped",Some(json!({"reason":"synthetic entry","threadId":1,"allThreadsStopped":true})))?;
                            f.response(seq,&command,None)?;
                            f.response(launch_request.take().ok_or("missing launch")?,"launch",None)?;
                            continue;
                        }
                        f.response(seq,&command,None)?;
                        if f.mode=="reverse" {
                            let reverse_seq=f.next();reverse_pending=Some(reverse_seq);
                            f.send(&Message::Request{seq:reverse_seq,command:"runInTerminal".into(),arguments:Some(json!({"args":["MUST","NOT","RUN"]}))})?;
                        }else{f.event("stopped",Some(json!({"reason":"synthetic fixture","threadId":1,"allThreadsStopped":true})))?;}
                    }
                    "setBreakpoints"=>{
                        source=args.get("source").and_then(|v|v.get("path")).and_then(Value::as_str).map(str::to_owned);
                        let rows=args.get("breakpoints").and_then(Value::as_array).ok_or("missing breakpoints")?.iter().enumerate()
                            .map(|(i,b)|json!({"id":i+1,"verified":true,"line":b["line"]})).collect::<Vec<_>>();
                        f.response(seq,&command,Some(json!({"breakpoints":rows})))?;
                        if f.mode == "inspection-only" {
                            if args.get("source").and_then(|s| s.get("path")).and_then(Value::as_str).is_none()
                                || args.get("source").and_then(|s| s.get("content")).is_some()
                            { return Err("inspection fixture only accepts source path".into()); }
                            f.event("stopped", Some(json!({"reason":"synthetic reported pause","threadId":1,"allThreadsStopped":true})))?;
                        }
                    }
                    "threads" if f.mode=="stall-request"=>{}
                    "threads"=>f.response(seq,&command,Some(json!({"threads":[{"id":1,"name":"synthetic main"}]})))?,
                    "stackTrace"=>{
                        let src=source.as_ref().map(|p|json!({"path":p}));
                        let mut frame=json!({"id":10,"name":"synthetic_frame","line":2,"column":1});
                        if let Some(src)=src {frame["source"]=src;}
                        f.response(seq,&command,Some(json!({"stackFrames":[frame],"totalFrames":1})))?;
                    }
                    "scopes"=>f.response(seq,&command,Some(json!({"scopes":[{"name":"Locals","variablesReference":20,"expensive":false}]})))?,
                    "variables"=>f.response(seq,&command,Some(json!({"variables":[{"name":"synthetic_counter","value":"42","type":"integer","variablesReference":0}]})))?,
                    "continue"=>{
                        if !target_reviewed { return Err("execution without target".into()); }
                        f.response(seq,&command,Some(json!({"allThreadsContinued":true})))?;
                        if output_trial {
                            // Controlled protocol messages only. No program
                            // is run and this synthetic marker is not evidence
                            // of third-party target execution.
                            f.event("output",Some(json!({"category":"stdout","output":"synthetic target output\n"})))?;
                            if f.mode == "output-terminated-first" {
                                f.event("terminated",None)?;
                            }
                            f.event("exited",Some(json!({"exitCode":17})))?;
                            f.event("output",Some(json!({"category":"stderr","output":"synthetic trailing output\n"})))?;
                            if f.mode == "output-no-termination" {
                                stall();
                            } else if f.mode != "output-terminated-first" {
                                f.event("terminated",None)?;
                            }
                            return Ok(());
                        }
                    },
                    "pause"=>{
                        if !target_reviewed { return Err("pause without target".into()); }
                        f.response(seq,&command,None)?;
                        f.event("stopped",Some(json!({"reason":"pause","threadId":1,"allThreadsStopped":true})))?;
                    },
                    "next"|"stepIn"|"stepOut"=>{
                        if !target_reviewed { return Err("execution without target".into()); }
                        f.response(seq,&command,None)?;
                        f.event("stopped",Some(json!({"reason":"step","threadId":1,"allThreadsStopped":true})))?;
                    }
                    "disconnect"=>{
                        if args.get("terminateDebuggee")!=Some(&json!(false)){return Err("fixture requires nonterminating disconnect".into());}
                        f.response(seq,&command,None)?;
                        if f.mode=="ignore-disconnect"{stall();}
                        return Ok(());
                    }
                    _=>return Err("non-allowlisted fixture command".into()),
                }
            }
            Message::Response {
                request_seq,
                success: false,
                command,
                ..
            } if Some(request_seq) == reverse_pending && command == "runInTerminal" => {
                reverse_pending = None;
                f.event(
                    "stopped",
                    Some(json!({"reason":"reverse denied","threadId":1,"allThreadsStopped":true})),
                )?;
            }
            _ => return Err("unexpected fixture message".into()),
        }
    }
    Ok(())
}
