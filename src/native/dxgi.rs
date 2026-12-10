use super::Result;
use crate::i18n::text;
use windows::Win32::{
    Foundation::{HWND, LUID},
    Graphics::{Dxgi::Common::*, Dxgi::*},
};
use windows::core::Interface;

pub(super) const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
pub(super) const VS4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vs4.dxbc"));
pub(super) const PS4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps4.dxbc"));

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Adapter {
    pub id: u64,
    pub name: String,
    pub output: Option<(i32, i32)>,
}
impl Adapter {
    pub fn token(&self) -> String {
        format!("luid:{:016x}", self.id)
    }
    pub fn label(&self) -> String {
        format!("{} [{}]", self.name, self.token())
    }
}
pub(super) fn luid(id: LUID) -> u64 {
    (id.HighPart as u64) << 32 | u64::from(id.LowPart)
}
fn enumerate() -> Result<Vec<(IDXGIAdapter1, Adapter)>> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut all = Vec::new();
        for i in 0.. {
            let adapter = match factory.EnumAdapters1(i) {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e.into()),
            };
            let desc = adapter.GetDesc1()?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let output = (0..)
                .map_while(|i| adapter.EnumOutputs(i).ok())
                .filter_map(|o| o.GetDesc().ok())
                .find(|o| o.AttachedToDesktop.as_bool())
                .map(|o| {
                    (
                        o.DesktopCoordinates.left + 16,
                        o.DesktopCoordinates.top + 16,
                    )
                });
            all.push((
                adapter,
                Adapter {
                    id: luid(desc.AdapterLuid),
                    name: String::from_utf16_lossy(
                        desc.Description.split(|&c| c == 0).next().unwrap(),
                    ),
                    output,
                },
            ));
        }
        Ok(all)
    }
}
pub(crate) fn adapters() -> Result<Vec<Adapter>> {
    Ok(enumerate()?.into_iter().map(|(_, a)| a).collect())
}

pub(super) fn device_luid(device: &impl Interface) -> Result<LUID> {
    unsafe {
        Ok(device
            .cast::<IDXGIDevice>()?
            .GetAdapter()?
            .GetDesc()?
            .AdapterLuid)
    }
}
pub(super) fn verify(card: &Adapter, actual: LUID) -> Result<()> {
    if card.id != luid(actual) {
        return Err(text!(
            error.gpu_mismatch,
            wanted = card.token(),
            actual = format!("luid:{:016x}", luid(actual))
        )
        .into());
    }
    Ok(())
}
pub(super) fn hardware_device<T>(
    wanted: Option<&Adapter>,
    mut create: impl FnMut(&IDXGIAdapter1) -> Result<(T, LUID)>,
) -> Result<(T, String)> {
    let mut last = None;
    for (adapter, info) in enumerate()? {
        if wanted.is_some_and(|w| w.id != info.id) {
            continue;
        }
        match create(&adapter).and_then(|(v, actual)| {
            verify(&info, actual)?;
            Ok(v)
        }) {
            Ok(value) => return Ok((value, info.label())),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| text!(error.dxgi_adapter).into()))
}

pub(super) fn legacy_desc(hwnd: HWND, width: u32, height: u32) -> DXGI_SWAP_CHAIN_DESC {
    DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: width,
            Height: height,
            Format: FORMAT,
            ..Default::default()
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 1,
        OutputWindow: hwnd,
        Windowed: true.into(),
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        ..Default::default()
    }
}

pub(super) fn capacity(bytes: usize) -> Result<u32> {
    bytes
        .max(4096)
        .checked_next_power_of_two()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| text!(error.dxgi_buffer).into())
}
