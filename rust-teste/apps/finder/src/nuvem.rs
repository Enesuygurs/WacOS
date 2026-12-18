//! Raízes do usuário e estados do Shell. Nenhum conteúdo de arquivo é aberto.
use comum::windows::{core::*, Storage::Provider::StorageProviderSyncRootManager, Win32::{System::Com::*, UI::Shell::{PropertiesSystem::*, *}}};
use comum::{pc,wz};
use std::{cell::RefCell, collections::HashMap, path::Path, sync::mpsc, time::{Duration,Instant}};

type Raiz = (String,String,u8);
pub const TIMER:usize=16;

fn incluir(v:&mut Vec<Raiz>,nome:String,path:String,id:u8){
    if Path::new(&path).is_absolute() && !v.iter().any(|r|crate::base::same_path(&r.1,&path)) {
        v.push((nome,path,id))
    }
}

fn descobrir()->Vec<Raiz>{
    let mut v=Vec::new();
    if let Ok(roots)=StorageProviderSyncRootManager::GetCurrentSyncRoots(){
        for root in roots {
            let Ok(path)=root.Path().and_then(|f| f.Path()) else {continue};
            let path=path.to_string_lossy();
            let id=root.Id().unwrap_or_default().to_string_lossy();
            let provider=id.split('!').next().unwrap_or_default();
            let label=Path::new(&path).file_name().map(|n|n.to_string_lossy().into_owned()).unwrap_or_else(||provider.into());
            let brand=match provider.to_ascii_lowercase().as_str(){
                "dropbox"=>4,"onedrive"=>1,"icloud"|"iclouddrive"=>2,"googledrive"=>3,_=>5
            };
            incluir(&mut v,label,path,brand);
        }
    }
    // Clientes antigos do Dropbox também permitem escolher outro volume.
    for key in ["LOCALAPPDATA","APPDATA"]{
        let Some(dir)=std::env::var_os(key) else {continue};
        let Ok(data)=std::fs::read(Path::new(&dir).join("Dropbox/info.json")) else {continue};
        let Ok(serde_json::Value::Object(accounts))=serde_json::from_slice(&data) else {continue};
        for account in accounts.values(){
            if let Some(p)=account["path"].as_str(){
                if Path::new(p).is_absolute() && Path::new(p).is_dir(){
                    let name=Path::new(p).file_name().unwrap_or_default().to_string_lossy();
                    incluir(&mut v,if name.to_lowercase().starts_with("dropbox"){name.into_owned()}else{format!("Dropbox ({name})")},p.into(),4);
                }
            }
        }
        if v.iter().any(|r|r.2==4){break}
    }
    v
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Estado { Nuvem, Local, Fixo, Transferindo, Erro, Aviso, Pausa }

// PKEY_StorageProviderState (propkey.h), SYNC_TRANSFER_STATUS e PLACEHOLDER_STATES.
fn converter(state:u32,transfer:u32,placeholder:u32)->Option<Estado>{
    use Estado::*;
    Some(match state{
        9=>return None,
        _ if transfer & 256 != 0=> return None,
        7=>Erro,
        _ if transfer & 16 != 0=>Erro,
        8=>Aviso,
        _ if transfer & 128 != 0=>Aviso,
        _ if transfer & 8 != 0=>Pausa,
        4..=6|10=>Transferindo,
        _ if transfer & 7 != 0=>Transferindo,
        1=>Nuvem,2=>Local,3=>Fixo,
        0 if placeholder & 8 != 0=>match placeholder & 3 {3=>Fixo,2=>Local,_=>Nuvem},
        _=>return None,
    })
}

fn ler(p:&str)->Option<Estado>{
    unsafe{
        let item:IShellItem2=SHCreateItemFromParsingName(pc(&wz(p)),None).ok()?;
        let get=|name:PCWSTR|{
            let mut k=PROPERTYKEY::default();
            PSGetPropertyKeyFromName(name,&mut k).and_then(|_|item.GetUInt32(&k)).unwrap_or(0)
        };
        let state=get(w!("System.StorageProviderState"));
        converter(state,get(w!("System.SyncTransferStatus")),if state==0{get(w!("System.FilePlaceholderStatus"))}else{0})
    }
}

type Estados=HashMap<String,Estado>;
fn consultar(paths:Vec<String>)->Estados{
    paths.into_iter().filter_map(|p|ler(&p).map(|e|(p,e))).collect()
}

#[derive(Default)]
struct Cache{
    roots:Vec<Raiz>,
    prefixes:Vec<String>,
    visible:Vec<String>,
    values:Estados,
    last:Option<Instant>,
    discovery:Option<Instant>,
    pending:Option<mpsc::Receiver<(Option<Vec<Raiz>>,Estados)>>,
    timer:bool,
}
thread_local!{static CACHE:RefCell<Cache>=RefCell::default();}

pub fn completar(v:&mut Vec<Raiz>){
    CACHE.with_borrow_mut(|c|{
        if crate::modo_foto(){c.roots=descobrir()}
        else if !c.timer && !crate::estado::s().hwnd.0.is_null(){
            crate::set_timer(TIMER,150);
            c.timer=true;
        }
        for (n,p,id) in &c.roots{incluir(v,n.clone(),p.clone(),*id)}
        c.prefixes=v.iter().map(|r|format!("{}\\",r.1.trim_end_matches('\\').to_lowercase())).collect();
    })
}

// IsReparseTagCloud do SDK. Também cobre itens fora das raízes conhecidas.
pub fn tag_cloud(tag: u32) -> bool {
    tag & !0xf000 == 0x9000001a
}

fn pertence(p: &str, prefixes: &[String]) -> bool {
    let lower = p.to_lowercase();
    prefixes.iter().any(|root| lower.starts_with(root) || lower == root.trim_end_matches('\\'))
}

pub fn linhas<'a>(items: impl Iterator<Item = &'a crate::base::Entry>) {
    CACHE.with_borrow_mut(|c|{
        let paths: Vec<_> = items.filter(|e| e.placeholder_nuvem || pertence(&e.path, &c.prefixes))
            .map(|e| e.path.clone()).collect();
        if paths!=c.visible{
            c.visible=paths;
            c.last=None;
            if crate::modo_foto(){c.values=consultar(c.visible.clone())}
            else { c.values.retain(|p,_| c.visible.contains(p)); }
        }
    })
}
pub fn estado(p:&str)->Option<Estado>{CACHE.with_borrow(|c|c.values.get(p).copied())}

pub fn tick(){
    use crate::estado::s;
    use comum::windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
    let h=s().hwnd;
    if unsafe{IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool()}{return}
    let mut sidebar=false;
    let mut redraw=false;
    CACHE.with_borrow_mut(|c|{
        if let Some(rx)=&c.pending{
            match rx.try_recv(){
                Ok((roots,values))=>{
                    if let Some(v)=roots{
                        sidebar=c.roots!=v;
                        c.roots=v;
                    }
                    redraw=c.values!=values;
                    c.values=values;
                }
                Err(mpsc::TryRecvError::Empty)=>return,
                Err(_)=>{}
            }
            c.pending=None;
        }
        let discovery=c.discovery.is_none_or(|t|t.elapsed()>=Duration::from_secs(60));
        let refresh=s().view==crate::base::View::List && !c.visible.is_empty() && c.last.is_none_or(|t|t.elapsed()>=Duration::from_secs(3));
        if !refresh && !discovery{return}
        if discovery{c.discovery=Some(Instant::now())}
        let paths=if refresh || (discovery && s().view==crate::base::View::List){c.last=Some(Instant::now());c.visible.clone()}else{vec![]};
        let (tx,rx)=mpsc::channel();
        if std::thread::Builder::new().spawn(move||unsafe{
            if CoInitializeEx(None,COINIT_MULTITHREADED).is_err(){return}
            let _=tx.send((discovery.then(descobrir),consultar(paths)));
            CoUninitialize();
        }).is_ok(){c.pending=Some(rx)}
    });
    if sidebar{crate::lateral::build_sidebar()}
    if sidebar||redraw{crate::invalidate()}
}

#[cfg(test)]
mod tests {
    use super::*;
    use Estado::*;

    #[test]
    fn estado_do_provedor_tem_prioridade_sobre_disponibilidade() {
        for (code, expected) in [(1,Nuvem),(2,Local),(3,Fixo),(4,Transferindo),(5,Transferindo),
            (6,Transferindo),(7,Erro),(8,Aviso),(10,Transferindo)] {
            assert_eq!(converter(code, 0, 15), Some(expected));
        }
        assert_eq!(converter(9, 0, 15), None);
        assert_eq!(converter(0, 0, 0), None);
        assert_eq!(converter(0, 0, 7), None);
        assert_eq!(converter(0, 0, 8), Some(Nuvem));
        assert_eq!(converter(0, 0, 14), Some(Local));
        assert_eq!(converter(0, 0, 15), Some(Fixo));
        assert_eq!(converter(2, 4, 0), Some(Transferindo));
        assert_eq!(converter(2, 12, 0), Some(Pausa));
        assert_eq!(converter(2, 20, 0), Some(Erro));
    }

    #[test]
    fn qualquer_provedor_sem_duplicar_raizes() {
        let mut roots = vec![];
        incluir(&mut roots, "Cloud".into(), r"D:\Cloud".into(), 5);
        incluir(&mut roots, "Cloud".into(), r"d:\cloud".into(), 5);
        incluir(&mut roots, "Inválida".into(), "relativa".into(), 5);
        assert_eq!(roots.len(), 1);
        let prefixes = [r"d:\cloud\".to_owned()];
        assert!(pertence(r"D:\Cloud\sub\arquivo", &prefixes));
        assert!(!pertence(r"D:\Cloud-old\arquivo", &prefixes));
        assert!(tag_cloud(0x9000f01a));
        assert!(!tag_cloud(0xa000000c));
    }

    #[test]
    fn subpastas_e_arquivos_fora_da_raiz() {
        use crate::base::Entry;
        let items = [
            Entry { path: r"D:\Cloud\sub\item".into(), ..Default::default() },
            Entry { path: r"D:\Outro\item".into(), placeholder_nuvem: true, ..Default::default() },
            Entry { path: r"D:\Local\item".into(), ..Default::default() },
        ];
        CACHE.with_borrow_mut(|c| c.prefixes = vec![r"d:\cloud\".into()]);
        linhas(items.iter());
        CACHE.with_borrow_mut(|c| {
            assert_eq!(c.visible, [items[0].path.clone(), items[1].path.clone()]);
            c.values.insert(items[0].path.clone(), Local);
        });
        linhas(items[1..].iter());
        assert_eq!(estado(&items[0].path), None);
    }
}
