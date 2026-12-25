//! Additional same-document navigation providers. Public method mapping is
//! used by the client and deterministic fixture; no arbitrary RPC method
//! names are accepted by the native adapter.
use serde_json::Value;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum NavigationProvider{Declaration,TypeDefinition,Implementation}
impl NavigationProvider{
    pub const ALL:[Self;3]=[Self::Declaration,Self::TypeDefinition,Self::Implementation];
    pub fn title(self)->&'static str{
        match self{Self::Declaration=>"Go to Declaration",Self::TypeDefinition=>"Go to Type Definition",Self::Implementation=>"Go to Implementations"}
    }
    pub fn method(self)->&'static str{
        match self{Self::Declaration=>"textDocument/declaration",Self::TypeDefinition=>"textDocument/typeDefinition",Self::Implementation=>"textDocument/implementation"}
    }
    pub fn capability(self)->&'static str{
        match self{Self::Declaration=>"declarationProvider",Self::TypeDefinition=>"typeDefinitionProvider",Self::Implementation=>"implementationProvider"}
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct NavigationCapabilities{declaration:bool,type_definition:bool,implementation:bool}
impl NavigationCapabilities{
    pub(crate) fn parse(caps:&serde_json::Map<String,Value>)->Self{
        let has=|kind:NavigationProvider|caps.get(kind.capability()).is_some_and(|v|v.as_bool()==Some(true)||v.is_object());
        Self{declaration:has(NavigationProvider::Declaration),type_definition:has(NavigationProvider::TypeDefinition),implementation:has(NavigationProvider::Implementation)}
    }
    pub fn supports(self,kind:NavigationProvider)->bool{
        match kind{NavigationProvider::Declaration=>self.declaration,NavigationProvider::TypeDefinition=>self.type_definition,NavigationProvider::Implementation=>self.implementation}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn capabilities_are_independent_and_only_true_or_option_objects_enable_navigation(){
        let declaration=NavigationProvider::Declaration;let type_def=NavigationProvider::TypeDefinition;let implementation=NavigationProvider::Implementation;
        for (caps,expected) in [
            (json!({}),[false,false,false]),
            (json!({"declarationProvider":true,"typeDefinitionProvider":{"workDoneProgress":false},"implementationProvider":false}),[true,true,false]),
            (json!({"declarationProvider":"true","typeDefinitionProvider":[],"implementationProvider":{"documentSelector":null}}),[false,false,true]),
        ]{
            let c=NavigationCapabilities::parse(caps.as_object().unwrap());
            assert_eq!([declaration,type_def,implementation].map(|k|c.supports(k)),expected);
        }
    }
}
