//! Explicit, inert local launch.json catalog. It never starts an adapter or
//! target, resolves command/env/input variables, executes preLaunchTask,
//! or infers another adapter. The exact reviewed common native payload is
//! created only for an explicitly selected row matching the active adapter.
use fe_dap::TargetSelection;
use fe_workspace::{FileStamp, Workspace};
use std::{path::{Component, Path, PathBuf}, sync::Arc};
const CONFIG: &str = ".vscode/launch.json";
const MAX_CONFIG: u64 = 256 * 1024;
const MAX_ROWS: usize = 128;
const MAX_ARGS: usize = 64;
const MAX_ARGUMENT_BYTES: usize = 16 * 1024;

type Result<T> = std::result::Result<T, String>;
#[derive(Debug)]
struct LaunchSpec {
    program: PathBuf,
    args: Vec<String>,
}
#[derive(Debug)]
pub(super) struct Entry {
    name: String,
    kind: String,
    spec: Result<LaunchSpec>,
}
impl Entry {
    pub(super) fn name(&self) -> &str { &self.name }
    pub(super) fn kind(&self) -> &str { &self.kind }
    pub(super) fn unsupported(&self) -> Option<&str> { self.spec.as_ref().err().map(String::as_str) }
}
pub(super) struct Catalog {
    root: Arc<Workspace>,
    identity: (u64,u64),
    adapter_id: String,
    stamp: FileStamp,
    contents: String,
    rows: Vec<Entry>,
    unsupported_auxiliary: bool,
}
impl Catalog {
    pub(super) fn load(root: Arc<Workspace>, adapter_id: &str) -> Result<Self> {
        if !adapter_id_valid(adapter_id) { return Err("No exact connected adapter ID.".into()); }
        let identity = root.root_identity().map_err(|e|e.to_string())?;
        let (stamp, contents) = read_config(&root, identity)?;
        let (rows,unsupported_auxiliary) = parse(&contents,root.root(),adapter_id)?;
        Ok(Self { root,identity,adapter_id:adapter_id.into(),stamp,contents,rows,unsupported_auxiliary })
    }
    pub(super) fn rows(&self) -> &[Entry] { &self.rows }
    pub(super) fn unsupported_auxiliary(&self) -> bool { self.unsupported_auxiliary }
    pub(super) fn belongs(&self, root:&Arc<Workspace>, adapter_id:&str) -> bool {
        Arc::ptr_eq(&self.root,root) && self.adapter_id==adapter_id
    }
    /// Fresh stamp/contents check without reading replacement config data.
    pub(super) fn recheck(&self, root:&Arc<Workspace>, adapter_id:&str) -> Result<()> {
        if !self.belongs(root,adapter_id) { return Err("Workspace or connected adapter changed; load launch.json again.".into()); }
        if root.file_stamp(CONFIG).ok() != Some(self.stamp) { return Err("launch.json changed; load and review it again.".into()); }
        let (stamp,contents) = read_config(root,self.identity)?;
        if stamp!=self.stamp || contents!=self.contents { return Err("launch.json changed; load and review it again.".into()); }
        Ok(())
    }
    pub(super) fn review(&self,index:usize,root:&Arc<Workspace>,adapter_id:&str)->Result<TargetSelection> {
        self.recheck(root,adapter_id)?;
        let entry=self.rows.get(index).ok_or("Choose one launch configuration.")?;
        let spec=entry.spec.as_ref().map_err(Clone::clone)?;
        let selection=inspect_target(root,&spec.program,spec.args.clone())?;
        self.recheck(root,adapter_id)?;
        Ok(selection)
    }
}
/// Verify the actual pathname against the already held root inode/device;
/// cached held-descriptor identity alone cannot detect path replacement.
pub(super) fn verify_root(root:&Workspace)->Result<()> {
    let identity=root.root_identity().map_err(|e|e.to_string())?;
    let fresh=Workspace::open(root.root()).map_err(|e|e.to_string())?;
    if fresh.root()!=root.root() || fresh.root_identity().ok()!=Some(identity) {
        return Err("Approved workspace folder changed; select it again.".into());
    }
    Ok(())
}
/// Reject non-descendant and escaped paths before examining an executable.
/// Canonical review is still independently repeated by fe_dap.
pub(super) fn inspect_target(root:&Workspace,program:&Path,args:Vec<String>)->Result<TargetSelection> {
    verify_root(root)?;
    if !safe_descendant(program,root.root()) {return Err("Target must be an absolute path within the approved workspace.".into());}
    let canonical=program.canonicalize().map_err(|e|e.to_string())?;
    if !safe_descendant(&canonical,root.root()) {return Err("Target path escapes the approved workspace.".into());}
    let selected=TargetSelection::inspect_selected(&canonical,root.root(),args).map_err(|e|e.to_string())?;
    verify_root(root)?;
    Ok(selected)
}
fn read_config(root:&Workspace,identity:(u64,u64))->Result<(FileStamp,String)> {
    verify_root(root)?;
    if root.root_identity().ok()!=Some(identity) {return Err("Approved workspace changed.".into());}
    let stamp=root.file_stamp(CONFIG).map_err(|e|e.to_string())?;
    if stamp.file_identity().0!=identity.0 || stamp.len_bytes()>MAX_CONFIG {return Err("launch.json is outside the root device or exceeds 256 KiB.".into());}
    let opened=root.read_document_matching(CONFIG,&stamp).map_err(|e|e.to_string())?;
    verify_root(root)?;
    if opened.stamp!=stamp || root.file_stamp(CONFIG).ok()!=Some(stamp) {return Err("launch.json changed while loading.".into());}
    Ok((stamp,opened.text))
}
fn literal(value:&str,limit:usize)->bool {
    value.len()<=limit && !value.contains("${") && !value.chars().any(super::native::unsafe_display_char)
}
fn adapter_id_valid(value:&str)->bool {
    !value.is_empty() && value.len()<=128 && value.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'))
}
fn safe_descendant(path:&Path,root:&Path)->bool {
    path.is_absolute() && path.to_str().is_some_and(|s|literal(s,4096))
        && path.strip_prefix(root).is_ok_and(|p|!p.as_os_str().is_empty() && p.components().all(|c|matches!(c,Component::Normal(_))))
}
fn program_path(value:&str,root:&Path)->Result<PathBuf> {
    let path=if let Some(relative)=value.strip_prefix("${workspaceFolder}/") {
        let relative=Path::new(relative);
        if relative.as_os_str().is_empty() || relative.is_absolute() || !relative.components().all(|c|matches!(c,Component::Normal(_))) {
            return Err("Program must be a literal descendant of ${workspaceFolder}.".into());
        }
        root.join(relative)
    }else{PathBuf::from(value)};
    if !safe_descendant(&path,root) {return Err("Program must be an absolute local workspace descendant or ${workspaceFolder}/literal-path.".into());}
    Ok(path)
}
fn parse(text:&str,root:&Path,adapter_id:&str)->Result<(Vec<Entry>,bool)> {
    if text.len() as u64>MAX_CONFIG {return Err("launch.json exceeds 256 KiB.".into());}
    let value=fe_settings::parse_jsonc(text)?;
    let object=value.as_object().ok_or("Expected a launch.json object.")?;
    if object.get("version").and_then(|v|v.as_str())!=Some("0.2.0") {return Err("Only launch.json version 0.2.0 is supported.".into());}
    if object.keys().any(|key|!matches!(key.as_str(),"version"|"configurations"|"compounds"|"inputs"|"$schema")) {
        return Err("Unsupported top-level launch.json field; no configuration reviewed.".into());
    }
    let auxiliary=object.contains_key("compounds")||object.contains_key("inputs");
    let configs=object.get("configurations").and_then(|v|v.as_array()).ok_or("Expected configurations array.")?;
    if configs.len()>MAX_ROWS {return Err("At most 128 launch configurations can be reviewed.".into());}
    let mut result=Vec::with_capacity(configs.len());
    for (index,row) in configs.iter().enumerate() {
        let name=row.get("name").and_then(|v|v.as_str()).filter(|s|!s.is_empty()&&literal(s,256));
        let kind=row.get("type").and_then(|v|v.as_str()).filter(|s|adapter_id_valid(s));
        let spec=(|| {
            let row=row.as_object().ok_or("Expected a configuration object.")?;
            if name.is_none() {return Err("Configuration needs a literal name (≤256 bytes).".into());}
            if kind!=Some(adapter_id) {return Err("Type must match the exact connected adapter ID.".into());}
            if row.get("request").and_then(|v|v.as_str())!=Some("launch") {return Err("Only launch requests are supported; attach is unavailable.".into());}
            if row.keys().any(|key|!matches!(key.as_str(),"name"|"type"|"request"|"program"|"cwd"|"args"|"stopOnEntry"|"noDebug")) {
                return Err("Unsupported launch option (including tasks, env, console, scripts and dynamic inputs).".into());
            }
            if row.get("stopOnEntry").is_some_and(|value|value.as_bool()!=Some(true)) || row.get("noDebug").is_some_and(|value|value.as_bool()!=Some(false)) {
                return Err("This profile requires stopOnEntry=true and noDebug=false.".into());
            }
            if row.get("cwd").is_some_and(|value|!value.as_str().is_some_and(|s|s=="${workspaceFolder}" || literal(s,4096)&&Path::new(s)==root)) {
                return Err("Working directory must be the exact approved workspace root.".into());
            }
            let program=program_path(row.get("program").and_then(|v|v.as_str()).ok_or("Enter a literal native program path.")?,root)?;
            let mut args=Vec::new();
            if let Some(raw)=row.get("args") {
                let raw=raw.as_array().ok_or("Arguments must be a literal array of strings.")?;
                if raw.len()>MAX_ARGS {return Err("At most 64 literal arguments are supported.".into());}
                for arg in raw {
                    let arg=arg.as_str().filter(|s|literal(s,4096)).ok_or("Arguments cannot contain variables, controls or oversized values.")?;
                    args.push(arg.to_owned());
                }
                if args.iter().map(String::len).sum::<usize>()>MAX_ARGUMENT_BYTES {return Err("Arguments exceed 16 KiB.".into());}
            }
            Ok(LaunchSpec {program,args})
        })();
        result.push(Entry {name:name.map(str::to_owned).unwrap_or_else(||format!("Configuration {}",index+1)),kind:kind.unwrap_or("unknown adapter").into(),spec});
    }
    Ok((result,auxiliary))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inert_jsonc_only_supports_exact_matching_native_launch_fields() {
        let root=Path::new("/tmp/fe-debug-config");
        let text=r#"{
            // inert Code-OSS catalog
            "version":"0.2.0", "compounds":[], "inputs":[],
            "configurations":[
              {"name":"same","type":"lldb","request":"launch","program":"${workspaceFolder}/target/bin","cwd":"${workspaceFolder}","args":["literal argument","$ENV stays literal"],},
              {"name":"same","type":"wrong","request":"launch","program":"${workspaceFolder}/x"},
              {"name":"attach","type":"lldb","request":"attach","program":"${workspaceFolder}/x"},
              {"name":"escape","type":"lldb","request":"launch","program":"${workspaceFolder}/../outside"},
              {"name":"outside","type":"lldb","request":"launch","program":"/tmp/outside"},
              {"name":"dynamic","type":"lldb","request":"launch","program":"${command:pick}"},
              {"name":"args","type":"lldb","request":"launch","program":"${workspaceFolder}/x","args":["${env:KEY}"]},
              {"name":"task","type":"lldb","request":"launch","program":"${workspaceFolder}/x","preLaunchTask":"build"},
              {"name":"env","type":"lldb","request":"launch","program":"${workspaceFolder}/x","env":{"TOKEN":"x"}},
              {"name":"cwd","type":"lldb","request":"launch","program":"${workspaceFolder}/x","cwd":"/tmp"},
              {"name":"unreviewed entry","type":"lldb","request":"launch","program":"${workspaceFolder}/x","stopOnEntry":false},
            ],
        }"#;
        let (rows,auxiliary)=parse(text,root,"lldb").unwrap();
        assert!(auxiliary);
        assert_eq!(rows.len(),11);
        let spec=rows[0].spec.as_ref().unwrap();
        assert_eq!(spec.program,root.join("target/bin"));
        assert_eq!(spec.args,["literal argument","$ENV stays literal"]);
        for row in &rows[1..] {assert!(row.unsupported().is_some(),"{}",row.name());}
    }
    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn exact_config_and_root_stamp_rechecked_without_executing_native_header_fixture() {
        use std::{fs,io::Read,os::unix::fs::{PermissionsExt,symlink}};
        let temp=tempfile::tempdir().unwrap();let outside=tempfile::tempdir().unwrap();
        let dir=temp.path().join("root");fs::create_dir_all(dir.join(".vscode")).unwrap();
        let root=Arc::new(Workspace::open(&dir).unwrap());
        let program=root.root().join("native-header");let mut header=[0;4];
        fs::File::open(std::env::current_exe().unwrap()).unwrap().read_exact(&mut header).unwrap();
        fs::write(&program,header).unwrap();fs::set_permissions(&program,fs::Permissions::from_mode(0o700)).unwrap();
        let config=r#"{"version":"0.2.0","configurations":[{"name":"fixed","type":"fixture","request":"launch","program":"${workspaceFolder}/native-header","args":["literal argument"]}]}"#;
        fs::write(dir.join(CONFIG),config).unwrap();
        let catalog=Catalog::load(root.clone(),"fixture").unwrap();
        assert!(catalog.rows()[0].unsupported().is_none());
        let review=catalog.review(0,&root,"fixture").unwrap();
        assert_eq!(review.executable(),program);assert_eq!(review.args(),["literal argument"]);
        assert!(catalog.review(0,&root,"other").is_err());
        assert!(catalog.review(0,&Arc::new(Workspace::open(&dir).unwrap()),"fixture").is_err());
        symlink(outside.path(),root.root().join("escape")).unwrap();
        assert!(inspect_target(&root,&root.root().join("escape"),vec![]).is_err());
        fs::write(dir.join(CONFIG),format!("{config}\n")).unwrap();
        assert!(catalog.review(0,&root,"fixture").is_err());
        let catalog=Catalog::load(root.clone(),"fixture").unwrap();
        fs::rename(&dir,temp.path().join("moved")).unwrap();fs::create_dir(&dir).unwrap();
        assert!(catalog.review(0,&root,"fixture").is_err());
        assert!(inspect_target(&root,&program,vec![]).is_err());
    }
}
