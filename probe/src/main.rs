#![cfg(windows)]
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, PCWSTR, Result};

type Make<'a> = &'a dyn Fn() -> Result<ID3D12Device>;

fn dead(d: &ID3D12Device) -> String {
    match unsafe { d.GetDeviceRemovedReason() } {
        Ok(()) => "alive".into(),
        Err(e) => format!("REMOVED {:#x}", e.code().0),
    }
}
fn remove(d: &ID3D12Device) {
    match d.cast::<ID3D12Device5>() {
        Ok(d) => unsafe { d.RemoveDevice() },
        Err(e) => println!("  no Device5: {e}"),
    }
}
fn share(a: &ID3D12Device, b: &ID3D12Device, format: DXGI_FORMAT) -> Result<()> {
    unsafe {
        let mut r: Option<ID3D12Resource> = None;
        a.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            D3D12_HEAP_FLAG_SHARED,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 64, Height: 64,
                DepthOrArraySize: 1, MipLevels: 1, Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, ..Default::default()
            },
            D3D12_RESOURCE_STATE_COMMON, None, &mut r)?;
        let h = a.CreateSharedHandle(&r.unwrap(), None, GENERIC_ALL.0, PCWSTR::null())?;
        let mut o: Option<ID3D12Resource> = None;
        let out = b.OpenSharedHandle(h, &mut o);
        CloseHandle(h)?;
        out
    }
}
fn scenario(name: &str, make: Make) {
    println!("== {name}");
    let (a, b) = match (make(), make()) {
        (Ok(a), Ok(b)) => (a, b),
        (a, b) => return println!("  cannot make two: {:?} {:?}", a.err(), b.err()),
    };
    println!("  same object: {}", a == b);
    println!("  share RGBA {:?}, NV12 {:?}", share(&a, &b, DXGI_FORMAT_R8G8B8A8_UNORM), share(&a, &b, DXGI_FORMAT_NV12));
    remove(&a);
    println!("  after removing a: a {}, b {}", dead(&a), dead(&b));
    match make() {
        Ok(c) => println!("  new one while a and b are held: ok, {}", dead(&c)),
        Err(e) => println!("  new one while a and b are held: FAILS {e}"),
    }
    drop((a, b));
    println!("  new one after letting go: {:?}", make().map(|d| dead(&d)));
}
fn from_factory(f: &ID3D12DeviceFactory, adapter: &IDXGIAdapter1) -> Result<ID3D12Device> {
    let mut d: Option<ID3D12Device> = None;
    unsafe { f.CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut d)? };
    Ok(d.unwrap())
}
fn raw(d: &wgpu::Device) -> ID3D12Device {
    unsafe { d.as_hal::<wgpu::hal::api::Dx12>().unwrap().raw_device().clone() }
}
fn with_wgpu(name: &str, sdk: Option<(u32, &str)>, warp: bool) {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::DX12;
    desc.backend_options.dx12.agility_sdk = sdk.map(|(v, p)| wgpu_types::Dx12AgilitySDK {
        sdk_version: v, sdk_path: p.into(), on_load_failure: wgpu_types::Dx12AgilitySDKLoadFailure::Error,
    });
    let instance = match std::panic::catch_unwind(|| wgpu::Instance::new(desc)) { Ok(i) => i, Err(_) => return println!("== {name}: no instance") };
    let make = || -> Result<ID3D12Device> {
        let options = wgpu::RequestAdapterOptions { force_fallback_adapter: warp, ..Default::default() };
        let fail = |e: String| { println!("  {e}"); windows::core::Error::from_hresult(E_FAIL) };
        let adapter = pollster::block_on(instance.request_adapter(&options)).map_err(|e| fail(e.to_string()))?;
        let (d, q) = pollster::block_on(adapter.request_device(&Default::default())).map_err(|e| fail(e.to_string()))?;
        let r = raw(&d);
        // Kept as the UI keeps its own.
        std::mem::forget((adapter, d, q));
        Ok(r)
    };
    scenario(name, &make);
}
fn main() -> Result<()> {
    let dll = std::env::args().nth(1).unwrap_or_default();
    let which = std::env::args().nth(2).unwrap_or_default();
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)?;
        let d = adapter.GetDesc1()?;
        println!("adapter {}", String::from_utf16_lossy(&d.Description).trim_end_matches('\0'));
        let config = || -> Result<ID3D12SDKConfiguration1> { let mut c: Option<ID3D12SDKConfiguration1> = None; D3D12GetInterface(&CLSID_D3D12SDKConfiguration, &mut c)?; Ok(c.unwrap()) };
        let sdk = |v: u32, p: &str| -> Result<ID3D12DeviceFactory> {
            let p = std::ffi::CString::new(p).unwrap();
            config()?.CreateDeviceFactory(v, PCSTR(p.as_ptr().cast()))
        };
        match which.as_str() {
            "legacy" => scenario("D3D12CreateDevice", &|| { let mut d: Option<ID3D12Device> = None; D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut d)?; Ok(d.unwrap()) }),
            "system" => {
                let mut f: Option<ID3D12DeviceFactory> = None;
                let got = D3D12GetInterface(&CLSID_D3D12DeviceFactory, &mut f);
                println!("factory of the system: {got:?}");
                if let Some(f) = f { scenario("the factory of the system", &|| from_factory(&f, &adapter)); }
            }
            "wlegacy" => with_wgpu("wgpu, D3D12CreateDevice", None, true),
            other => {
                let v: u32 = other.trim_start_matches('w').parse().unwrap();
                if other.starts_with('w') { with_wgpu(&format!("wgpu SDK {v} at {dll:?}"), Some((v, &dll)), true) }
                else { match sdk(v, &dll) { Ok(f) => scenario(&format!("SDK {v} at {dll:?}"), &|| from_factory(&f, &adapter)), Err(e) => println!("== SDK {v} at {dll:?}: no factory: {e}") } }
            }
        }
        let m = windows::Win32::System::LibraryLoader::GetModuleHandleA(windows::core::s!("D3D12Core.dll"));
        if let Ok(m) = m { let mut b = [0u16; 400]; let n = windows::Win32::System::LibraryLoader::GetModuleFileNameW(Some(m), &mut b); println!("  core: {}", String::from_utf16_lossy(&b[..n as usize])); }
    }
    Ok(())
}
