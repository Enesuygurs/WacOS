//! src\tools\perfil.cpp: perfil de CPU simples de um processo (para achar o que o Shell gasta parado):
//!   perfil.exe <pid> [segundos]     (da raiz do repositório: o .pdb fica em bin\obj)
//! A cada ~2 ms suspende as threads que gastaram CPU desde a última olhada, lê a pilha (StackWalk64) e conta por
//! função. Mostra as funções do próprio programa mais vistas (com símbolos do .pdb, se houver) e a pilha completa
//! mais comum. (O Shell em Rust chama WacOSShell.exe também: o filtro "WacOSShell!" serve aos dois.)
use std::collections::{HashMap, HashSet};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Diagnostics::Debug::*;
use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
use comum::windows::Win32::System::SystemInformation::{GetTickCount, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64};
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

unsafe extern "system" fn tabela(p: HANDLE, a: u64) -> *mut core::ffi::c_void {
    SymFunctionTableAccess64(p, a)
}
unsafe extern "system" fn base(p: HANDLE, a: u64) -> u64 {
    SymGetModuleBase64(p, a)
}

unsafe fn sym(p: HANDLE, a: u64) -> String {
    #[repr(C)]
    struct Buf {
        si: SYMBOL_INFO,
        nome: [u8; 256],
    }
    let mut b: Buf = std::mem::zeroed();
    b.si.SizeOfStruct = std::mem::size_of::<SYMBOL_INFO>() as u32;
    b.si.MaxNameLen = 255;
    let mut disp = 0u64;
    let mut mi = IMAGEHLP_MODULE64 { SizeOfStruct: std::mem::size_of::<IMAGEHLP_MODULE64>() as u32, ..std::mem::zeroed() };
    let tem = SymGetModuleInfo64(p, a, &mut mi).is_ok();
    let cstr = |v: &[u8]| {
        let n = v.iter().position(|&c| c == 0).unwrap_or(v.len());
        String::from_utf8_lossy(&v[..n]).into_owned()
    };
    let m = if tem { cstr(std::slice::from_raw_parts(mi.ModuleName.as_ptr() as *const u8, mi.ModuleName.len())) } else { "?".into() };
    if SymFromAddr(p, a, Some(&mut disp), &mut b.si).is_ok() {
        let n = std::slice::from_raw_parts(b.si.Name.as_ptr() as *const u8, b.si.NameLen.min(255) as usize);
        return format!("{m}!{}", String::from_utf8_lossy(n));
    }
    format!("{m}+{:X}", a.wrapping_sub(mi.BaseOfImage))
}

fn top(m: &HashMap<String, i32>, n: usize, title: &str, total: i32) {
    let mut v: Vec<(i32, &String)> = m.iter().map(|(k, c)| (*c, k)).collect();
    v.sort_by(|a, b| b.cmp(a));
    println!("{title}");
    for (c, k) in v.into_iter().take(n) {
        println!("  {c:5} {:5.1}%  {k}", 100.0 * c as f64 / total.max(1) as f64);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 2 {
        println!("perfil <pid> [segundos]");
        std::process::exit(1);
    }
    let pid: u32 = a[1].parse().unwrap_or(0);
    let secs: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(10);
    unsafe {
        let Ok(proc_) = OpenProcess(PROCESS_ALL_ACCESS, false, pid) else {
            println!("sem acesso ao processo");
            std::process::exit(1);
        };
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES);
        // o exe só guarda o nome do .pdb: procura aqui, em bin\obj e no _NT_SYMBOL_PATH
        let mut busca = String::from(".;bin\\obj");
        if let Ok(x) = std::env::var("_NT_SYMBOL_PATH") {
            busca = format!("{busca};{x}");
        }
        let _ = SymInitializeW(proc_, &HSTRING::from(busca), true);
        let (mut own, mut incl, mut stacks) = (HashMap::<String, i32>::new(), HashMap::<String, i32>::new(), HashMap::<String, i32>::new());
        let mut last: HashMap<u32, u64> = HashMap::new();
        let mut samples = 0;
        let end = GetTickCount() + secs * 1000;
        while GetTickCount() < end {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else { break };
            let mut te = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut ok = Thread32First(snap, &mut te).is_ok();
            while ok {
                if te.th32OwnerProcessID == pid {
                    if let Ok(th) = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, false, te.th32ThreadID) {
                        let mut cyc = 0u64;
                        let _ = QueryThreadCycleTime(th, &mut cyc);
                        // gastou ciclos desde a última olhada
                        let ran = last.get(&te.th32ThreadID).map(|&c| cyc.wrapping_sub(c) > 20000).unwrap_or(false);
                        last.insert(te.th32ThreadID, cyc);
                        if ran && SuspendThread(th) != u32::MAX {
                            #[repr(C, align(16))]
                            struct Ctx(CONTEXT);
                            let mut ctx: Ctx = std::mem::zeroed();
                            #[cfg(target_arch = "x86_64")]
                            {
                                ctx.0.ContextFlags = CONTEXT_FULL_AMD64;
                            }
                            #[cfg(target_arch = "aarch64")]
                            {
                                ctx.0.ContextFlags = CONTEXT_FULL_ARM64;
                            }
                            if GetThreadContext(th, &mut ctx.0).is_ok() {
                                let mut sf: STACKFRAME64 = std::mem::zeroed();
                                #[cfg(target_arch = "x86_64")]
                                {
                                    sf.AddrPC.Offset = ctx.0.Rip;
                                    sf.AddrFrame.Offset = ctx.0.Rbp;
                                    sf.AddrStack.Offset = ctx.0.Rsp;
                                }
                                #[cfg(target_arch = "aarch64")]
                                {
                                    sf.AddrPC.Offset = ctx.0.Pc;
                                    sf.AddrFrame.Offset = ctx.0.Anonymous.Anonymous.Fp;
                                    sf.AddrStack.Offset = ctx.0.Sp;
                                }
                                sf.AddrPC.Mode = AddrModeFlat;
                                sf.AddrFrame.Mode = AddrModeFlat;
                                sf.AddrStack.Mode = AddrModeFlat;
                                let mut fr = Vec::new();
                                for _ in 0..24 {
                                    #[cfg(target_arch = "x86_64")]
                                    let maquina = IMAGE_FILE_MACHINE_AMD64.0 as u32;
                                    #[cfg(target_arch = "aarch64")]
                                    let maquina = IMAGE_FILE_MACHINE_ARM64.0 as u32;
                                    if !StackWalk64(maquina, proc_, th, &mut sf, &mut ctx.0 as *mut _ as *mut _, None, Some(tabela), Some(base), None).as_bool() {
                                        break;
                                    }
                                    if sf.AddrPC.Offset == 0 {
                                        break;
                                    }
                                    fr.push(sym(proc_, sf.AddrPC.Offset));
                                }
                                if !fr.is_empty() {
                                    samples += 1;
                                    *own.entry(fr[0].clone()).or_default() += 1;
                                    let mut seen = HashSet::new();
                                    for f in &fr {
                                        if seen.insert(f.clone()) {
                                            *incl.entry(f.clone()).or_default() += 1;
                                        }
                                    }
                                    let s: String = fr.iter().take(14).map(|f| format!("    {f}\n")).collect();
                                    *stacks.entry(s).or_default() += 1;
                                }
                            }
                            ResumeThread(th);
                        }
                        let _ = CloseHandle(th);
                    }
                }
                ok = Thread32Next(snap, &mut te).is_ok();
            }
            let _ = CloseHandle(snap);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        println!("amostras: {samples}");
        let ours: HashMap<String, i32> = incl.iter().filter(|(k, _)| k.starts_with("WacOSShell!")).map(|(k, c)| (k.clone(), *c)).collect();
        top(&ours, 40, "funcoes do Shell (inclusivo):", samples);
        top(&own, 15, "onde estava (proprio):", samples);
        let mut v: Vec<(i32, &String)> = stacks.iter().map(|(k, c)| (*c, k)).collect();
        v.sort_by(|a, b| b.cmp(a));
        for (i, (c, s)) in v.into_iter().take(6).enumerate() {
            print!("pilha {} ({c}):\n{s}", i + 1);
        }
    }
}
