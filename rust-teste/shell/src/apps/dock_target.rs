//! Um AppUserModelID identifica a janela, mas só os IDs registrados em
//! AppsFolder servem para abrir um app. Nunca troque a identidade do grupo
//! ao recuperar o destino. As consultas ao disco e ao Shell ficam fora da UI.
use super::*;
use std::path::Path;

const APPS: &str = "shell:AppsFolder\\";

fn registered(target: &str) -> Option<String> {
    unsafe {
        let w = wz(target);
        let item = SHCreateItemFromParsingName::<_, _, IShellItem2>(pc(&w), None).ok()?;
        let Ok(raw) = item.GetString(&PKEY_Link_TargetParsingPath) else {
            // Há itens do Shell sem caminho no sistema de arquivos.
            return Some(String::new());
        };
        let path = from_w(raw.as_wide());
        CoTaskMemFree(Some(raw.0 as *const _));
        Some(path)
    }
}

fn standalone(exe: &str) -> bool {
    let path = Path::new(exe);
    path.is_absolute() && exe.ends_with(".exe") && !exe.contains("\\windowsapps\\")
        && !matches!(base_name(exe),
            "applicationframehost.exe" | "runtimebroker.exe" | "explorer.exe" | "rundll32.exe" |
            "dllhost.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe" | "wscript.exe" | "cscript.exe" |
            "java.exe" | "javaw.exe" | "python.exe" | "pythonw.exe" | "mshta.exe" | "mmc.exe" |
            "update.exe" | "msedgewebview2.exe" | "msedge_proxy.exe" | "chrome_proxy.exe")
}

fn profile_dir(id: &str) -> Option<String> {
    let profile = id.strip_prefix("aumid:yandex.userdata.")?;
    if profile == "default" {
        return Some("Default".into());
    }
    let n = profile.strip_prefix("profile")?;
    if n.is_empty() || n.len() > 8 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(format!("Profile {n}"))
}

#[derive(Debug, PartialEq)]
pub(super) enum Repair {
    Target(String),
    Profile(String),
}

pub(super) fn resolve(a: &App, local: &str) -> Option<Repair> {
    resolve_with(a, local, registered, |s| Path::new(s).is_file())
}

fn resolve_with(a: &App, local: &str, lookup: impl Fn(&str) -> Option<String>, file: impl Fn(&str) -> bool) -> Option<Repair> {
    if a.finder || a.id.contains('!') || a.exe.is_empty() || chrome_exe(&a.exe) || app_da_web(&a.id, &a.exe) {
        return None;
    }
    let link = lower(&a.launch).ends_with(".lnk");
    if link {
        if file(&a.launch) {
            return None;
        }
    } else if let Some(id) = a.launch.strip_prefix(APPS) {
        if id.contains('!') || lookup(&a.launch).is_some() {
            return None;
        }
    } else if !a.launch.is_empty() {
        let current = lower(&a.launch);
        if !current.ends_with(".exe") || current == lower(&a.exe) || file(&a.launch) {
            return None;
        }
    }

    let exe = lower(&a.exe);
    if !standalone(&exe) || !file(&a.exe) {
        return None;
    }
    // Prefira a entrada do Menu Iniciar: conserva argumentos e diretório
    // de trabalho. Um nome igual não identifica o mesmo programa.
    if link || a.launch.is_empty() {
        if let Some(id) = a.id.strip_prefix("aumid:") {
            let full = format!("{APPS}{id}");
            if lookup(&full).is_some_and(|p| lower(&p) == exe) {
                return Some(Repair::Target(full));
            }
        }
    }
    if is_shared_browser_exe(&exe) && a.id.starts_with("aumid:") {
        if exe.ends_with(r"\yandex\yandexbrowser\application\browser.exe") && a.id.starts_with("aumid:yandex.userdata.") {
            let profile = profile_dir(&a.id)?;
            let dir = Path::new(local).join(r"Yandex\YandexBrowser\User Data").join(&profile);
            return (Path::new(local).is_absolute() && file(dir.join("Preferences").to_str()?))
                .then_some(Repair::Profile(profile));
        }
        // Um perfil desconhecido ou um atalho de app da Web não é o navegador padrão.
        if a.id.contains('.') {
            return None;
        }
    }
    Some(Repair::Target(a.exe.clone()))
}

pub(super) fn with_profile(profile: &str, args: &str) -> String {
    let mut flags = format!(r#"--profile-directory="{profile}""#);
    if !args.is_empty() {
        flags.push(' ');
        flags.push_str(args);
    }
    flags
}

// A consulta pode terminar depois de uma nova fixação ou de o usuário
// remover o ícone. Nesse caso o resultado antigo não deve sobrescrevê-lo.
pub(super) fn save_target(a: &App, old: &str, target: &str) {
    let (id, old, exe, target) = (a.id.clone(), old.to_owned(), a.exe.clone(), target.to_owned());
    shell::na_interface(Box::new(move || {
        if let Some(x) = list().iter_mut().find(|x| x.pinned && x.id == id && x.launch == old && x.exe == exe) {
            x.launch = target;
            save();
        }
    }));
}

pub(super) fn on_pin(a: &App) {
    if a.finder || !a.launch.starts_with(APPS) || a.id.contains('!') || a.exe.is_empty() {
        return;
    }
    let pin = App { id: a.id.clone(), launch: a.launch.clone(), exe: a.exe.clone(), ..Default::default() };
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if ci.is_ok() {
            if let Some(Repair::Target(target)) = resolve(&pin, "") {
                save_target(&pin, &pin.launch, &target);
            }
            CoUninitialize();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, launch: &str, exe: &str) -> App {
        App { id: id.into(), launch: launch.into(), exe: exe.into(), pinned: true, ..Default::default() }
    }

    #[test]
    fn keeps_existing_links_and_registered_ids() {
        let mut a = app("aumid:editor", r"C:\Desktop\Editor.lnk", r"C:\Editor\App.exe");
        assert_eq!(resolve_with(&a, "", |_| panic!(), |_| true), None);
        a.launch = format!("{APPS}Editor");
        assert_eq!(resolve_with(&a, "", |_| Some(String::new()), |_| panic!()), None);
        a.launch = r"C:\Desktop\Editor.url".into();
        assert_eq!(resolve_with(&a, "", |_| panic!(), |_| panic!()), None);
    }

    #[test]
    fn missing_link_prefers_registered_app_with_matching_exe() {
        let a = app("aumid:chromium", r"C:\Desktop\Old.lnk", r"C:\Chromium\chrome.exe");
        let file = |s: &str| s == a.exe;
        let found = resolve_with(&a, "", |s| {
            assert_eq!(s, format!("{APPS}chromium"));
            Some(lower(&a.exe))
        }, file);
        assert_eq!(found, Some(Repair::Target(format!("{APPS}chromium"))));
        let other = resolve_with(&a, "", |_| Some(r"C:\Other\chrome.exe".into()), file);
        assert_eq!(other, Some(Repair::Target(a.exe.clone())));
    }

    #[test]
    fn non_registered_window_id_and_old_shortcut_use_installed_program() {
        for launch in [r"shell:AppsFolder\Editor.Transient", r"C:\Old.lnk", r"C:\Old\Editor.exe", ""] {
            let a = app("aumid:editor.transient", launch, r"C:\Tools\Editor.exe");
            assert_eq!(resolve_with(&a, "", |_| None, |s| s == a.exe), Some(Repair::Target(a.exe.clone())));
            assert_eq!(resolve_with(&a, "", |_| None, |_| false), None);
        }
    }

    #[test]
    fn yandex_preserves_profile_and_extra_arguments() {
        let a = app("aumid:yandex.userdata.profile1", r"shell:AppsFolder\Yandex.UserData.Profile1", r"C:\Yandex\YandexBrowser\Application\browser.exe");
        let result = resolve_with(&a, r"C:\Local", |_| None, |s| {
            s == a.exe || s == r"C:\Local\Yandex\YandexBrowser\User Data\Profile 1\Preferences"
        });
        assert_eq!(result, Some(Repair::Profile("Profile 1".into())));
        assert_eq!(with_profile("Profile 1", ""), r#"--profile-directory="Profile 1""#);
        assert_eq!(with_profile("Profile 1", r#""C:\My File.csv""#), r#"--profile-directory="Profile 1" "C:\My File.csv""#);
        assert_eq!(with_profile("Profile 1", "--new-window"), r#"--profile-directory="Profile 1" --new-window"#);
        assert_eq!(resolve_with(&a, r"C:\Local", |_| None, |s| s == a.exe), None);
        assert_eq!(profile_dir("aumid:yandex.userdata.default"), Some("Default".into()));
        assert_eq!(profile_dir(r"aumid:yandex.userdata.profile1\.."), None);
    }

    #[test]
    fn never_substitutes_another_app_or_shared_host() {
        for (id, exe) in [
            ("aumid:store!app", r"C:\Runs\Example.exe"),
            ("aumid:msedge._crx_123", r"C:\Edge\msedge.exe"),
            ("aumid:chrome.profile-1", r"C:\Google\Chrome\Application\chrome.exe"),
            ("aumid:other.profile", r"C:\Tools\browser.exe"),
            ("aumid:store", r"C:\WindowsApps\App\store.exe"),
            ("aumid:tool", r"C:\Windows\System32\rundll32.exe"),
            ("aumid:tool", r"C:\Windows\explorer.exe"),
            ("aumid:tool", "app.exe"),
            ("aumid:tool", r"C:\File.txt"),
        ] {
            let a = app(id, r"shell:AppsFolder\Missing", exe);
            assert_eq!(resolve_with(&a, "", |_| None, |_| true), None, "{id}");
        }
    }
}
