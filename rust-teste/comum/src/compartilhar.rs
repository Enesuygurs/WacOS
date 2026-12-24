//! A janela de Compartilhar do Windows para arquivos e pastas (issue #1101). O verbo "windows.modernshare" só existe no
//! menu novo do Windows 11 (CommandStore), não no IContextMenu clássico nem no ShellExecuteEx: por ele nada abria.

use windows::core::*;
use windows::ApplicationModel::DataTransfer::{DataRequest, DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
use windows::Win32::Foundation::{E_INVALIDARG, HWND};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::IDataTransferManagerInterop;

thread_local! {
    /// o pedido anterior de cada janela: o gerente é um só por janela e guardaria todos os tratadores
    static PEDIDOS: std::cell::RefCell<std::collections::HashMap<isize, (DataTransferManager, EventRegistrationToken)>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// abre a folha de Compartilhar em cima de `dono` (uma janela deste processo, na thread dela)
pub fn mostrar(dono: HWND, caminhos: &[String]) -> Result<()> {
    let Some(primeiro) = caminhos.first() else { return Err(E_INVALIDARG.into()) };
    let titulo = HSTRING::from(std::path::Path::new(primeiro).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| primeiro.clone()));
    let caminhos = caminhos.to_vec();
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let gerente: DataTransferManager = unsafe { interop.GetForWindow(dono)? };
    if let Some((g, t)) = PEDIDOS.with(|p| p.borrow_mut().remove(&(dono.0 as isize))) {
        let _ = g.RemoveDataRequested(t);
    }
    let token = gerente.DataRequested(&TypedEventHandler::new(move |_, args: &Option<DataRequestedEventArgs>| {
        let Some(args) = args else { return Ok(()) };
        let pedido = args.Request()?;
        pedido.Data()?.Properties()?.SetTitle(&titulo)?; // sem título o Windows recusa o pedido
        let espera = pedido.GetDeferral()?;
        let caminhos = caminhos.clone();
        // achar os arquivos espera o Windows: noutra thread, para não prender a janela
        std::thread::spawn(move || {
            unsafe {
                let com = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
                if let Err(e) = preencher(&pedido, &caminhos) {
                    let _ = pedido.FailWithDisplayText(&HSTRING::from(e.message()));
                }
                let _ = espera.Complete();
                drop((pedido, espera));
                if com {
                    RoUninitialize();
                }
            }
        });
        Ok(())
    }))?;
    PEDIDOS.with(|p| p.borrow_mut().insert(dono.0 as isize, (gerente, token)));
    unsafe { interop.ShowShareUIForWindow(dono) }
}
fn preencher(pedido: &DataRequest, caminhos: &[String]) -> Result<()> {
    let itens = itens(caminhos)?;
    pedido.Data()?.SetStorageItemsReadOnly(&windows::Foundation::Collections::IIterable::<IStorageItem>::try_from(itens)?)
}
fn itens(caminhos: &[String]) -> Result<Vec<Option<IStorageItem>>> {
    caminhos
        .iter()
        .map(|c| {
            let h = HSTRING::from(c.as_str());
            if std::path::Path::new(c).is_dir() {
                StorageFolder::GetFolderFromPathAsync(&h)?.get()?.cast().map(Some)
            } else {
                StorageFile::GetFileFromPathAsync(&h)?.get()?.cast().map(Some)
            }
        })
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn arquivo_e_pasta_viram_itens_e_o_que_nao_existe_falha() {
        std::thread::spawn(|| {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
            let dir = std::env::temp_dir().join(format!("wacos-compartilhar-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let arq = dir.join("nota com espaço.txt");
            std::fs::write(&arq, "oi").unwrap();
            let cs = [arq.to_string_lossy().into_owned(), dir.to_string_lossy().into_owned()];
            let nomes: Vec<String> = itens(&cs).unwrap().iter().map(|i| i.as_ref().unwrap().Name().unwrap().to_string()).collect();
            let falta = itens(&[dir.join("nada.txt").to_string_lossy().into_owned()]);
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(nomes[0], "nota com espaço.txt");
            assert_eq!(nomes[1], dir.file_name().unwrap().to_string_lossy());
            assert!(falta.is_err());
        })
        .join()
        .unwrap();
    }
}
