//! IDesktopWallpaper diagnostics. Without arguments it only reads.
//! `diag set <monitor number> <file> [sta]` puts the file on that monitor.
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
use windows::core::{HSTRING, PCWSTR};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sta = args.iter().any(|a| a == "sta");
    unsafe {
        let _ = CoInitializeEx(None, if sta { COINIT_APARTMENTTHREADED } else { COINIT_MULTITHREADED });
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).unwrap();
        println!("status: {:?}", dw.GetStatus().map(|s| s.0));
        println!("position: {:?}", dw.GetPosition().map(|p| p.0));
        let n = dw.GetMonitorDevicePathCount().unwrap();
        let mut ids = Vec::new();
        for i in 0..n {
            let id = dw.GetMonitorDevicePathAt(i).unwrap().to_string().unwrap();
            let w = HSTRING::from(id.as_str());
            let rect = dw.GetMonitorRECT(&w);
            let cur = dw.GetWallpaper(&w).map(|p| p.to_string().unwrap_or_default());
            println!("{i}: {id}\n   rect {:?}\n   wallpaper {:?}", rect.map(|r| (r.left, r.top, r.right, r.bottom)), cur);
            ids.push(id);
        }
        if args.first().map(String::as_str) == Some("set") {
            let i: usize = args[1].parse().unwrap();
            let mut path = args[2].clone();
            if args.iter().any(|a| a == "canon") {
                path = std::fs::canonicalize(&path).unwrap().to_string_lossy().into_owned();
                println!("canonical: {path}");
            }
            let file = HSTRING::from(path.as_str());
            let id = HSTRING::from(ids[i].as_str());
            println!("set ({}): {:?}", if sta { "STA" } else { "MTA" }, dw.SetWallpaper(&id, &file));
            println!("now: {:?}", dw.GetWallpaper(&id).map(|p| p.to_string().unwrap_or_default()));
            let _ = PCWSTR::null();
        }
    }
}
