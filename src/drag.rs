use super::{Handle, PathBuf, actions, list, searching, tab, view, virtual_folder};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
    },
    core::*,
};
use windows_sys::Win32::UI::{Controls::*, WindowsAndMessaging::SendMessageW};
fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: 15,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}
#[implement(IDataObject, IDropSource)]
struct Files(Vec<PathBuf>);
impl IDataObject_Impl for Files_Impl {
    fn QueryGetData(&self, p: *const FORMATETC) -> HRESULT {
        unsafe {
            if !p.is_null() && (*p).cfFormat == 15 && (*p).tymed & 1 != 0 {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }
    }
    fn GetData(&self, p: *const FORMATETC) -> Result<STGMEDIUM> {
        self.QueryGetData(p).ok()?;
        let data =
            unsafe { actions::encode_drop(&self.0) }.map_err(|_| Error::from(E_OUTOFMEMORY))?;
        Ok(STGMEDIUM {
            tymed: 1,
            u: STGMEDIUM_0 {
                hGlobal: HGLOBAL(data),
            },
            ..Default::default()
        })
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}
impl IDropSource_Impl for Files_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & 1 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}
pub unsafe fn start() {
    let paths = view::selected();
    if paths.is_empty() {
        return;
    }
    let data: IDataObject = Files(paths).into();
    if let Ok(source) = data.cast::<IDropSource>() {
        let mut effect = DROPEFFECT_NONE;
        let _ = DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect);
    }
}
#[implement(IDropTarget)]
struct Target {
    owner: usize,
    accepted: std::cell::Cell<bool>,
}
unsafe fn destination(pt: &POINTL) -> Option<PathBuf> {
    let mut hit = LVHITTESTINFO::default();
    hit.pt.x = pt.x;
    hit.pt.y = pt.y;
    windows_sys::Win32::Graphics::Gdi::ScreenToClient(list(), &mut hit.pt);
    let i = SendMessageW(
        list(),
        LVM_HITTEST,
        0,
        (&mut hit as *mut LVHITTESTINFO) as isize,
    );
    if !tab(|t| t.path == super::TRASH) {
        if let Some(p) = tab(|t| {
            t.rows
                .get(i as usize)
                .filter(|r| r.dir)
                .map(|r| r.path.clone())
        }) {
            return Some(p);
        }
    }
    if virtual_folder() || searching() {
        return None;
    }
    Some(tab(|t| t.path.clone().into()))
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.accepted
            .set(unsafe { data.ok()?.QueryGetData(&format()).is_ok() });
        self.DragOver(keys, pt, effect)
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *effect = if self.accepted.get() && (*effect).0 & 1 != 0 && destination(pt).is_some() {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.accepted.set(false);
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            let allow = (*effect).0 & 1 != 0 && self.accepted.replace(false);
            *effect = DROPEFFECT_NONE;
            if !allow {
                return Ok(());
            }
            let Some(dst) = destination(pt) else {
                return Ok(());
            };
            let mut medium = data.ok()?.GetData(&format())?;
            let paths = if medium.tymed == 1 {
                actions::decode_drop(medium.u.hGlobal.0).unwrap_or_default()
            } else {
                vec![]
            };
            ReleaseStgMedium(&mut medium);
            if paths.is_empty() {
                return Ok(());
            }
            actions::task(self.owner as Handle, move || {
                for src in paths {
                    super::engine::transfer(&src, &dst, false)?
                }
                Ok(())
            });
            *effect = DROPEFFECT_COPY;
        }
        Ok(())
    }
}
pub unsafe fn register(h: Handle) -> Result<()> {
    OleInitialize(None)?;
    let target: IDropTarget = Target {
        owner: h as usize,
        accepted: std::cell::Cell::new(false),
    }
    .into();
    RegisterDragDrop(HWND(list()), &target)
}
pub unsafe fn unregister(_: Handle) {
    let _ = RevokeDragDrop(HWND(list()));
}
