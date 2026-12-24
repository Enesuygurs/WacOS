//! Finder-owned ZIP browser. Virtual entries never become Shell paths.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;

use comum::windows::core::{w, PCWSTR};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, SetFocus, VK_ESCAPE, VK_RETURN, VK_SPACE,
};
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{from_pcwstr, pc, tr_pick, wz};

use crate::zip_vfs::{Archive, Entry};

const CLASS: PCWSTR = w!("WacOSFinderZipBrowser");
const LIST: usize = 101;
const UP: usize = 102;
const PREVIEW: usize = 103;
const EXTRACT: usize = 104;
const OPEN: usize = 105;
const POLL_WORKER: usize = 1;

enum Request {
    List(PathBuf),
    Preview(PathBuf),
    Extract {
        current: PathBuf,
        selection: Vec<PathBuf>,
        destination: PathBuf,
    },
}

enum Response {
    List(PathBuf, Vec<Entry>),
    Preview(String),
    Extracted(PathBuf),
    Error(String),
}

fn archive_worker(
    path: PathBuf,
    requests: Receiver<Request>,
    responses: Sender<Response>,
    closed: Arc<AtomicBool>,
) {
    let mut archive = match Archive::open(&path) {
        Ok(archive) => archive,
        Err(error) => {
            let _ = responses.send(Response::Error(error.to_string()));
            return;
        }
    };
    let root = PathBuf::new();
    if responses
        .send(Response::List(root.clone(), archive.list(&root)))
        .is_err()
    {
        return;
    }
    for request in requests {
        let result = match request {
            Request::List(path) => Ok(Response::List(path.clone(), archive.list(&path))),
            Request::Preview(path) => archive.preview(&path).map(Response::Preview),
            Request::Extract {
                current,
                selection,
                destination,
            } => archive
                .extract(&current, &selection, &destination, &closed)
                .map(Response::Extracted),
        };
        if responses
            .send(result.unwrap_or_else(|error| Response::Error(error.to_string())))
            .is_err()
        {
            break;
        }
    }
}

struct Browser {
    window: HWND,
    list: HWND,
    location: HWND,
    preview: HWND,
    status: HWND,
    up: HWND,
    open: HWND,
    quick_look: HWND,
    extract: HWND,
    name: String,
    folder: PathBuf,
    rows: Vec<Entry>,
    busy: bool,
    closed: Arc<AtomicBool>,
    request: Sender<Request>,
    response: Receiver<Response>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

thread_local! {
    static WINDOWS: RefCell<HashMap<isize, Rc<RefCell<Browser>>>> = RefCell::new(HashMap::new());
}

fn browser(window: HWND) -> Option<Rc<RefCell<Browser>>> {
    WINDOWS.with(|windows| windows.borrow().get(&(window.0 as isize)).cloned())
}

pub fn open(owner: HWND, path: &str) {
    unsafe {
        match create_browser(owner, PathBuf::from(path)) {
            Ok(window) => {
                let _ = ShowWindow(window, SW_SHOWNORMAL);
                let _ = SetFocus(window);
            }
            Err(error) => {
                let message = wz(&format!("{}\n{error}", tr_pick("Não foi possível abrir o arquivo ZIP.", "Could not open ZIP browser.")));
                let title = wz(&tr_pick("Arquivo ZIP", "ZIP Archive"));
                MessageBoxW(owner, pc(&message), pc(&title), MB_ICONERROR);
            }
        }
    }
}

unsafe fn create_browser(owner: HWND, path: PathBuf) -> Result<HWND, Box<dyn std::error::Error>> {
    let instance: HINSTANCE = GetModuleHandleW(None)?.into();
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
        lpszClassName: CLASS,
        ..Default::default()
    });
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let title = wz(&format!("{name} - Finder"));
    let scale = GetDpiForWindow(owner).max(96) as i32;
    let window = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        CLASS,
        pc(&title),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        740 * scale / 96,
        465 * scale / 96,
        owner,
        None,
        instance,
        None,
    )?;
    let result = (|| {
        let list = control(
            window,
            w!("LISTBOX"),
            w!(""),
            LIST,
            WS_EX_CLIENTEDGE,
            WS_TABSTOP
                | WS_VSCROLL
                | WS_HSCROLL
                | WINDOW_STYLE((LBS_NOTIFY | LBS_EXTENDEDSEL | LBS_NOINTEGRALHEIGHT) as u32),
        )?;
        let preview = control(
            window,
            w!("EDIT"),
            pc(&wz(&tr_pick("Selecione um arquivo e escolha Visualização Rápida.", "Select a file and choose Quick Look."))),
            0,
            WS_EX_CLIENTEDGE,
            WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
        )?;
        let location = control(
            window,
            w!("STATIC"),
            w!(""),
            0,
            WINDOW_EX_STYLE(0),
            WINDOW_STYLE(0),
        )?;
        let status = control(
            window,
            w!("STATIC"),
            pc(&wz(&tr_pick("Lendo o arquivo ZIP…", "Reading ZIP archive..."))),
            0,
            WINDOW_EX_STYLE(0),
            WINDOW_STYLE(0),
        )?;
        let up = button(window, &tr_pick("Acima", "Up"), UP)?;
        let open = button(window, &tr_pick("Abrir Pasta", "Open Folder"), OPEN)?;
        let quick_look = button(window, &tr_pick("Visualização Rápida", "Quick Look"), PREVIEW)?;
        let extract = button(window, &tr_pick("Extrair Seleção…", "Extract Selected..."), EXTRACT)?;
        let (request, requests) = mpsc::channel();
        let (responses, response) = mpsc::channel();
        let closed = Arc::new(AtomicBool::new(false));
        let worker_closed = Arc::clone(&closed);
        std::thread::Builder::new()
            .name("finder-zip".into())
            .spawn(move || archive_worker(path, requests, responses, worker_closed))?;
        Ok::<_, Box<dyn std::error::Error>>(Browser {
            window,
            list,
            location,
            preview,
            status,
            up,
            open,
            quick_look,
            extract,
            name,
            folder: PathBuf::new(),
            rows: Vec::new(),
            busy: true,
            closed,
            request,
            response,
        })
    })();
    let ui = match result {
        Ok(ui) => ui,
        Err(error) => {
            let _ = DestroyWindow(window);
            return Err(error);
        }
    };
    ui.layout();
    ui.update_buttons();
    WINDOWS.with(|windows| {
        windows
            .borrow_mut()
            .insert(window.0 as isize, Rc::new(RefCell::new(ui)))
    });
    SetTimer(window, POLL_WORKER, 30, None);
    Ok(window)
}

unsafe fn control(
    window: HWND,
    class: PCWSTR,
    caption: PCWSTR,
    id: usize,
    ex: WINDOW_EX_STYLE,
    style: WINDOW_STYLE,
) -> comum::windows::core::Result<HWND> {
    let handle = CreateWindowExW(
        ex,
        class,
        caption,
        WS_CHILD | WS_VISIBLE | style,
        0,
        0,
        0,
        0,
        window,
        HMENU(id as *mut c_void),
        None,
        None,
    )?;
    let font = GetStockObject(DEFAULT_GUI_FONT);
    SendMessageW(handle, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
    Ok(handle)
}

unsafe fn button(window: HWND, label: &str, id: usize) -> comum::windows::core::Result<HWND> {
    control(
        window,
        w!("BUTTON"),
        pc(&wz(label)),
        id,
        WINDOW_EX_STYLE(0),
        WS_TABSTOP,
    )
}

/// mensagens do leitor de ZIP (português, inglês); o leitor devolve sempre a inglesa
const ERROS_ZIP: &[(&str, &str)] = &[
    ("Este ZIP tem itens demais.", "This ZIP contains too many entries."),
    ("Este ZIP tem nomes em conflito.", "This ZIP contains conflicting names."),
    ("Um item do ZIP é arquivo e pasta ao mesmo tempo.", "A ZIP member is both a file and a folder."),
    ("Selecione um arquivo para ver a prévia.", "Select a file to preview."),
    ("A Visualização Rápida só mostra arquivos de texto dentro de ZIPs.", "Quick Look supports text files inside ZIPs."),
    ("Selecione itens da pasta atual do ZIP.", "Select entries from the current ZIP folder."),
    ("Um item do ZIP não tem o tamanho declarado.", "A ZIP entry did not match its declared size."),
    ("Extração cancelada.", "Extraction cancelled."),
    ("Escolha um destino sem links nem junções.", "Choose a destination without links or junctions."),
    ("Escolha uma pasta de destino com caminho completo.", "Choose an absolute destination folder."),
    ("Não há nome livre para a pasta de extração.", "No free extraction folder name."),
    ("O arquivo não está mais disponível.", "The archive is no longer available."),
];

/// a mensagem de erro no idioma do sistema; as do Windows já vêm traduzidas e passam direto
fn erro_zip(message: &str) -> String {
    match ERROS_ZIP.iter().find(|(_, en)| *en == message) {
        Some((pt, en)) => tr_pick(pt, en),
        None => message.to_string(),
    }
}

fn set_text(window: HWND, text: &str) {
    let _ = unsafe { SetWindowTextW(window, pc(&wz(text))) };
}

impl Browser {
    unsafe fn layout(&self) {
        let mut r = RECT::default();
        let _ = GetClientRect(self.window, &mut r);
        let dpi = GetDpiForWindow(self.window).max(96) as i32;
        let scale = |value| value * dpi / 96;
        let pad = scale(12);
        let button_height = scale(28);
        let header = scale(26);
        let buttons_top = (r.bottom - pad - button_height).max(0);
        let status_top = buttons_top - scale(24);
        let body_top = pad + header;
        let body_height = (status_top - body_top - scale(5)).max(0);
        let half = (r.right - 3 * pad).max(0) / 2;
        let place = |control, x, y, width: i32, height| {
            let _ = MoveWindow(control, x, y, width.max(0), height, true);
        };
        place(self.location, pad, pad, r.right - 2 * pad, header);
        place(self.list, pad, body_top, half, body_height);
        place(self.preview, 2 * pad + half, body_top, half, body_height);
        place(self.status, pad, status_top, r.right - 2 * pad, scale(21));
        place(self.up, pad, buttons_top, scale(64), button_height);
        place(
            self.open,
            pad + scale(72),
            buttons_top,
            scale(100),
            button_height,
        );
        place(
            self.quick_look,
            pad + scale(180),
            buttons_top,
            scale(96),
            button_height,
        );
        place(
            self.extract,
            pad + scale(284),
            buttons_top,
            scale(144),
            button_height,
        );
    }

    fn selected(&self) -> Vec<&Entry> {
        unsafe {
            let count = SendMessageW(self.list, LB_GETSELCOUNT, WPARAM(0), LPARAM(0)).0;
            if count <= 0 {
                return Vec::new();
            }
            let mut indices = vec![0i32; count as usize];
            let read = SendMessageW(
                self.list,
                LB_GETSELITEMS,
                WPARAM(indices.len()),
                LPARAM(indices.as_mut_ptr() as isize),
            )
            .0;
            if read < 0 {
                return Vec::new();
            }
            indices.truncate(read as usize);
            indices
                .into_iter()
                .filter_map(|index| self.rows.get(index as usize))
                .collect()
        }
    }

    fn update_buttons(&self) {
        let selected = if self.busy {
            Vec::new()
        } else {
            self.selected()
        };
        unsafe {
            let _ = EnableWindow(self.list, !self.busy);
            let _ = EnableWindow(self.up, !self.busy && !self.folder.as_os_str().is_empty());
            let _ = EnableWindow(
                self.open,
                matches!(selected.as_slice(), [entry] if entry.directory),
            );
            let _ = EnableWindow(
                self.quick_look,
                matches!(selected.as_slice(), [entry] if !entry.directory),
            );
            let _ = EnableWindow(self.extract, !selected.is_empty());
        }
    }

    fn send(&mut self, request: Request, message: &str) {
        if self.request.send(request).is_err() {
            set_text(self.status, &erro_zip("The archive is no longer available."));
            return;
        }
        self.busy = true;
        set_text(self.status, message);
        self.update_buttons();
        unsafe {
            SetTimer(self.window, POLL_WORKER, 30, None);
        }
    }

    fn poll(&mut self) {
        let result = match self.response.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Response::Error("The archive is no longer available.".into())
            }
        };
        let _ = unsafe { KillTimer(self.window, POLL_WORKER) };
        self.busy = false;
        let focus_list = matches!(result, Response::List(..));
        match result {
            Response::List(path, rows) => self.fill(path, rows),
            Response::Preview(text) => {
                set_text(
                    self.preview,
                    &text.replace("\r\n", "\n").replace('\n', "\r\n"),
                );
                set_text(self.status, &tr_pick("Visualização Rápida", "Quick Look"));
            }
            Response::Extracted(path) => {
                set_text(self.status, &tr_pick("Extraído para {}", "Extracted to {}").replace("{}", &path.display().to_string()))
            }
            Response::Error(error) => set_text(self.status, &erro_zip(&error)),
        }
        self.update_buttons();
        if focus_list {
            let _ = unsafe { SetFocus(self.list) };
        }
    }

    fn fill(&mut self, path: PathBuf, rows: Vec<Entry>) {
        self.folder = path;
        self.rows = rows;
        let location = self.folder.display();
        set_text(self.location, &format!("{}\\{location}", self.name));
        set_text(self.preview, &tr_pick("Selecione um arquivo e escolha Visualização Rápida.", "Select a file and choose Quick Look."));
        set_text(self.status, &tr_pick("{} itens", "{} items").replace("{}", &self.rows.len().to_string()));
        unsafe {
            SendMessageW(self.list, WM_SETREDRAW, WPARAM(0), LPARAM(0));
            SendMessageW(self.list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
            SendMessageW(
                self.list,
                LB_INITSTORAGE,
                WPARAM(self.rows.len()),
                LPARAM((self.rows.len() * 64) as isize),
            );
            for entry in &self.rows {
                let mut name = entry
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if entry.directory {
                    name.push('\\');
                }
                let name = wz(&name);
                let inserted = SendMessageW(
                    self.list,
                    LB_ADDSTRING,
                    WPARAM(0),
                    LPARAM(name.as_ptr() as isize),
                );
                if inserted.0 < 0 {
                    SendMessageW(self.list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
                    self.rows.clear();
                    set_text(self.status, &tr_pick("Não foi possível mostrar a pasta do ZIP.", "Could not display the ZIP folder."));
                    break;
                }
            }
            SendMessageW(self.list, WM_SETREDRAW, WPARAM(1), LPARAM(0));
            let _ = InvalidateRect(self.list, None, true);
        }
    }

    fn command(&mut self, id: usize) {
        if self.busy {
            return;
        }
        if id == UP {
            if let Some(parent) = self.folder.parent() {
                self.send(Request::List(parent.to_path_buf()), &tr_pick("Lendo a pasta…", "Reading folder..."));
            }
            return;
        }
        let selected = self.selected();
        match (id, selected.as_slice()) {
            (OPEN | LIST, [entry]) if entry.directory => {
                self.send(Request::List(entry.path.clone()), &tr_pick("Lendo a pasta…", "Reading folder..."));
            }
            (PREVIEW | LIST, [entry]) if !entry.directory => {
                set_text(self.preview, "");
                self.send(Request::Preview(entry.path.clone()), &tr_pick("Carregando a prévia…", "Loading preview..."));
            }
            (EXTRACT, _) if !selected.is_empty() => {
                let selection = selected.iter().map(|entry| entry.path.clone()).collect();
                match unsafe { pick_destination(self.window) } {
                    Ok(Some(destination)) => self.send(
                        Request::Extract {
                            current: self.folder.clone(),
                            selection,
                            destination,
                        },
                        &tr_pick("Extraindo os itens selecionados…", "Extracting selected entries..."),
                    ),
                    Ok(None) => {}
                    Err(error) => set_text(self.status, &error.to_string()),
                }
            }
            _ => {}
        }
    }
}

unsafe fn pick_destination(owner: HWND) -> comum::windows::core::Result<Option<PathBuf>> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    dialog.SetOptions(
        dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
    )?;
    dialog.SetTitle(pc(&wz(&tr_pick("Escolha onde extrair os itens selecionados", "Choose where to extract selected entries"))))?;
    if let Err(error) = dialog.Show(owner) {
        // HRESULT_FROM_WIN32(ERROR_CANCELLED)
        return if error.code() == comum::windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = PathBuf::from(from_pcwstr(PCWSTR(name.0)));
    CoTaskMemFree(Some(name.0.cast()));
    Ok(Some(path))
}

pub unsafe fn translate_message(message: &MSG) -> bool {
    let root = GetAncestor(message.hwnd, GA_ROOT);
    let Some(ui) = browser(root) else {
        return false;
    };
    if message.message == WM_KEYDOWN {
        let key = message.wParam.0 as u16;
        if key == VK_ESCAPE.0 {
            let _ = PostMessageW(root, WM_CLOSE, WPARAM(0), LPARAM(0));
            return true;
        }
        if let Ok(mut ui) = ui.try_borrow_mut() {
            if message.hwnd == ui.list && (key == VK_RETURN.0 || key == VK_SPACE.0) {
                ui.command(if key == VK_RETURN.0 { LIST } else { PREVIEW });
                return true;
            }
        }
    }
    IsDialogMessageW(root, message).as_bool()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCDESTROY {
        WINDOWS.with(|windows| windows.borrow_mut().remove(&(window.0 as isize)));
    }
    if let Some(ui) = browser(window) {
        if let Ok(mut ui) = ui.try_borrow_mut() {
            match message {
                WM_SIZE => ui.layout(),
                WM_GETMINMAXINFO => {
                    let limits = &mut *(lparam.0 as *mut MINMAXINFO);
                    let dpi = GetDpiForWindow(window).max(96) as i32;
                    limits.ptMinTrackSize.x = 480 * dpi / 96;
                    limits.ptMinTrackSize.y = 280 * dpi / 96;
                }
                WM_TIMER if wparam.0 == POLL_WORKER => ui.poll(),
                WM_COMMAND => {
                    let id = wparam.0 & 0xffff;
                    let message = (wparam.0 >> 16) as u32;
                    if id == LIST && message == LBN_SELCHANGE {
                        ui.update_buttons();
                    } else if id != LIST || message == LBN_DBLCLK {
                        ui.command(id);
                    }
                }
                _ => return DefWindowProcW(window, message, wparam, lparam),
            }
            return LRESULT(0);
        }
    }
    DefWindowProcW(window, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{Duration, Instant};

    unsafe fn settle(window: HWND) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let ui = browser(window).unwrap();
        loop {
            SendMessageW(window, WM_TIMER, WPARAM(POLL_WORKER), LPARAM(0));
            if !ui.borrow().busy {
                break;
            }
            assert!(Instant::now() < deadline, "ZIP browser worker timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn native_controls_open_a_zip_folder_and_preview_a_file() {
        let path =
            std::env::temp_dir().join(format!("wacos-zip-browser-{}.zip", std::process::id()));
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        writer
            .start_file("notes/hello.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"Hello from the ZIP").unwrap();
        drop(writer.finish().unwrap());

        unsafe {
            let window = create_browser(HWND::default(), path.clone()).unwrap();
            let ui = browser(window).unwrap();
            settle(window);
            let list = ui.borrow().list;
            assert_eq!(SendMessageW(list, LB_GETCOUNT, WPARAM(0), LPARAM(0)).0, 1);
            SendMessageW(list, LB_SETSEL, WPARAM(1), LPARAM(0));
            SendMessageW(window, WM_COMMAND, WPARAM(OPEN), LPARAM(0));
            settle(window);
            assert_eq!(ui.borrow().folder, PathBuf::from("notes"));
            SendMessageW(list, LB_SETSEL, WPARAM(1), LPARAM(0));
            SendMessageW(window, WM_COMMAND, WPARAM(PREVIEW), LPARAM(0));
            settle(window);
            let mut text = [0u16; 128];
            let length = GetWindowTextW(ui.borrow().preview, &mut text);
            assert_eq!(
                String::from_utf16_lossy(&text[..length as usize]),
                "Hello from the ZIP"
            );
            SendMessageW(window, WM_COMMAND, WPARAM(UP), LPARAM(0));
            settle(window);
            assert!(ui.borrow().folder.as_os_str().is_empty());
            DestroyWindow(window).unwrap();
            assert!(browser(window).is_none());
            drop(ui);
        }
        // The source is held by the worker until it observes that the browser closed.
        let deadline = Instant::now() + Duration::from_secs(1);
        while std::fs::remove_file(&path).is_err() {
            assert!(
                Instant::now() < deadline,
                "ZIP worker kept the fixture open"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
