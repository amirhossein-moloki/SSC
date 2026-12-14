// Dev-only device-loss trigger for scenario F. Runs an infinite compute shader
// so the OS TDR watchdog (~2 s) removes the D3D11 device; the tool then reports
// GetDeviceRemovedReason and exits 0. Unsafe is confined to the Windows API
// calls of this harness; it is not a workspace member and not part of the app.
use std::time::{Duration, Instant};
use windows::core::PCSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice};

const SHADER: &str = r#"
RWStructuredBuffer<uint> buf : register(u0);
[numthreads(1,1,1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint guard = buf[0] ^ tid.x;
    // FXC's loop analysis rejects loops it can prove never exit (X3696);
    // [fastopt] + a UAV condition keeps the loop without that check.
    [fastopt] [allow_uav_condition]
    while (guard != 0xDEADBEEFu) {
        buf[0] = guard ^ 1u;
        guard = buf[0];
    }
}
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let max_seconds: f64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.ok_or("D3D11CreateDevice returned no device")?;

        let mut blob = None;
        let mut errs = None;
        D3DCompile(
            SHADER.as_ptr() as *const _,
            SHADER.len(),
            None,
            None,
            None,
            PCSTR::from_raw(b"main\0".as_ptr()),
            PCSTR::from_raw(b"cs_5_0\0".as_ptr()),
            0,
            0,
            &mut blob,
            Some(&mut errs),
        )
        .map_err(|e| {
            let msg = errs
                .as_ref()
                .map(|b| {
                    let bytes = std::slice::from_raw_parts(
                        b.GetBufferPointer() as *const u8,
                        b.GetBufferSize(),
                    );
                    String::from_utf8_lossy(bytes).into_owned()
                })
                .unwrap_or_default();
            format!("D3DCompile failed: {e} {msg}")
        })?;
        let code = blob.ok_or("D3DCompile returned no blob")?;
        let bytecode =
            std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize());

        let mut shader = None;
        device.CreateComputeShader(bytecode, None, Some(&mut shader)).map_err(|e| format!("CreateComputeShader: {e}"))?;
        let shader = shader.ok_or("no compute shader")?;

        let context = device.GetImmediateContext().map_err(|e| format!("GetImmediateContext: {e}"))?;
        context.CSSetShader(&shader, None);
        context.Dispatch(1, 1, 1);
        context.Flush();
        println!("infinite dispatch submitted; waiting for TDR (max {max_seconds:.0} s)");

        let start = Instant::now();
        loop {
            match device.GetDeviceRemovedReason() {
                Err(e) => {
                    println!(
                        "device removed after {:.1} s: HRESULT 0x{:08X}",
                        start.elapsed().as_secs_f64(),
                        e.code().0 as u32
                    );
                    return Ok(());
                }
                Ok(()) if start.elapsed().as_secs_f64() > max_seconds => {
                    println!("device not removed within {max_seconds:.0} s");
                    std::process::exit(2);
                }
                Ok(()) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    }
}
