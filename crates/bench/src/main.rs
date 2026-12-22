//! WallpaperManager benchmarks (spec section 13).
//!
//!   wpm-bench gen --files N --dirs M --out <folder> [--depth 3]
//!   wpm-bench scan --src <folder> [--runs 10] [--work <folder>]
//!   wpm-bench pick [--work <folder>] [--runs 10]
//!   wpm-bench render --src <file> [--width 1920] [--height 1080] [--runs 10]
//!
//! Each operation is repeated `--runs` times; the median and 95th percentile are printed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rayon::prelude::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use wpm_core::index::Index;
use wpm_core::picker::Cycle;
use wpm_core::render::Wic;
use wpm_core::scanner::{self, Progress, ScanConfig, SourceSpec};

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().cloned() else { return usage() };
    let opts = parse(&args[1..]);
    print_machine();
    match cmd.as_str() {
        "gen" => generate(&opts),
        "scan" => scan(&opts),
        "pick" => pick(&opts),
        "render" => render(&opts),
        _ => usage(),
    }
}

fn usage() {
    eprintln!(
        "wpm-bench gen --files N --dirs M --out <папка> [--depth 3]\n\
         wpm-bench scan --src <папка> [--runs 10] [--work <папка>]\n\
         wpm-bench pick [--work <папка>] [--runs 10]\n\
         wpm-bench render --src <файл> [--width 1920] [--height 1080] [--runs 10]"
    );
    std::process::exit(2);
}

fn parse(args: &[String]) -> HashMap<String, String> {
    let mut m = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(k) = args[i].strip_prefix("--") {
            let v = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned().unwrap_or_default();
            if !v.is_empty() {
                i += 1;
            }
            m.insert(k.to_string(), v);
        }
        i += 1;
    }
    m
}

fn num(opts: &HashMap<String, String>, key: &str, default: u64) -> u64 {
    opts.get(key).and_then(|v| v.replace('_', "").parse().ok()).unwrap_or(default)
}

fn work_dir(opts: &HashMap<String, String>) -> PathBuf {
    let dir = opts.get("work").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("wpm-bench"));
    std::fs::create_dir_all(&dir).expect("рабочая папка");
    dir
}

fn print_machine() {
    let cpu = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    let mut mem = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let ram = unsafe { GlobalMemoryStatusEx(&mut mem) }.map(|_| mem.ullTotalPhys / (1 << 30)).unwrap_or(0);
    println!("Машина: {cpu}, {threads} потоков, {ram} ГБ памяти");
}

fn report(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    println!("{name}: медиана {}, p95 {} ({} прогонов)", fmt(at(0.5)), fmt(at(0.95)), times.len());
}

fn fmt(d: Duration) -> String {
    if d >= Duration::from_secs(1) {
        format!("{:.2} с", d.as_secs_f64())
    } else if d >= Duration::from_millis(1) {
        format!("{:.1} мс", d.as_secs_f64() * 1e3)
    } else {
        format!("{:.1} мкс", d.as_secs_f64() * 1e6)
    }
}

/// Test collection: small valid JPEGs in a folder tree of the given depth.
fn generate(opts: &HashMap<String, String>) {
    let files = num(opts, "files", 10_000);
    let dirs = num(opts, "dirs", 500).max(1);
    let depth = num(opts, "depth", 3).max(1) as u32;
    let Some(out) = opts.get("out").map(PathBuf::from) else { return usage() };

    let wic = Wic::new().expect("WIC");
    let tmp = work_dir(opts).join("templates");
    std::fs::create_dir_all(&tmp).unwrap();
    // 16 different 64×48 pictures, so that files differ in content
    let templates: Vec<Vec<u8>> = (0..16u32)
        .map(|t| {
            let (w, h) = (64u32, 48u32);
            let mut px = vec![0u8; (w * h * 3) as usize];
            for y in 0..h {
                for x in 0..w {
                    let o = ((y * w + x) * 3) as usize;
                    px[o] = (x * 4 + t * 16) as u8;
                    px[o + 1] = (y * 5 + t * 8) as u8;
                    px[o + 2] = (t * 15) as u8;
                }
            }
            let p = tmp.join(format!("t{t}.jpg"));
            wic.encode_bgr_to_file(&px, w, h, &p, 90).expect("шаблон JPEG");
            std::fs::read(&p).unwrap()
        })
        .collect();

    // Folder i gets a path made of the digits of i in base `branch`
    let branch = (dirs as f64).powf(1.0 / depth as f64).ceil().max(2.0) as u64;
    let dir_path = |i: u64| {
        let mut p = out.clone();
        let mut v = i;
        for level in 0..depth {
            p.push(format!("d{}_{}", level, v % branch));
            v /= branch;
        }
        p
    };
    let start = Instant::now();
    (0..dirs).into_par_iter().for_each(|d| {
        let dp = dir_path(d);
        std::fs::create_dir_all(&dp).unwrap();
        let mut j = d;
        while j < files {
            std::fs::write(dp.join(format!("img{j:07}.jpg")), &templates[(j % 16) as usize]).unwrap();
            j += dirs;
        }
    });
    let bytes: usize = templates.iter().map(|t| t.len()).sum::<usize>() / templates.len();
    println!("Создано {files} файлов по ~{bytes} байт в {dirs} папках за {}", fmt(start.elapsed()));
}

fn scan_config(src: &Path, wic: &Wic) -> ScanConfig {
    ScanConfig {
        sources: vec![SourceSpec { path: src.to_path_buf(), recursive: true }],
        skip_hidden: true,
        follow_reparse_points: false,
        min_file_bytes: 0,
        extensions: wic.supported_extensions().into_iter().collect(),
        exclude_paths: Vec::new(),
        exclude_names: Vec::new(),
        threads: 4,
    }
}

fn scan(opts: &HashMap<String, String>) {
    let Some(src) = opts.get("src").map(PathBuf::from) else { return usage() };
    let runs = num(opts, "runs", 10).max(1);
    let wic = Wic::new().expect("WIC");
    let cfg = scan_config(&src, &wic);
    let mut times = Vec::new();
    let mut last = None;
    for _ in 0..runs {
        let progress = Progress::default();
        let t = Instant::now();
        let r = scanner::scan(&cfg, &progress);
        times.push(t.elapsed());
        last = Some(r);
    }
    let r = last.unwrap();
    println!("Найдено {} файлов в {} папках", r.files, r.dirs);
    report("Полный обход (файловый кэш тёплый, кроме первого прогона)", times);

    let path = work_dir(opts).join("index.bin");
    let t = Instant::now();
    let bytes = r.builder.to_bytes();
    std::fs::write(&path, &bytes).unwrap();
    println!("Индекс {:.1} МБ записан за {}", bytes.len() as f64 / 1048576.0, fmt(t.elapsed()));

    let mut load = Vec::new();
    for _ in 0..runs {
        let t = Instant::now();
        let idx = Index::open(&path).expect("индекс открывается");
        load.push(t.elapsed());
        drop(idx);
    }
    report("Загрузка индекса (с проверкой CRC)", load);
}

fn pick(opts: &HashMap<String, String>) {
    let runs = num(opts, "runs", 10).max(1);
    let path = work_dir(opts).join("index.bin");
    let idx = Index::open(&path).expect("сначала выполни scan: индекса нет");
    let n = idx.file_count() as u64;
    let mut times = Vec::new();
    let mut cycle = Cycle::new(n);
    let mut sink = 0usize;
    for _ in 0..runs {
        let t = Instant::now();
        for _ in 0..1000 {
            let (i, _) = cycle.next().unwrap();
            let _ = idx.file_flags(i as u32);
            sink += idx.file_path(i as u32).as_os_str().len();
        }
        times.push(t.elapsed() / 1000);
    }
    std::hint::black_box(sink);
    report(&format!("Выбор картинки с путём ({n} файлов в индексе)"), times);
}

fn render(opts: &HashMap<String, String>) {
    let Some(src) = opts.get("src").map(PathBuf::from) else { return usage() };
    let (w, h) = (num(opts, "width", 1920) as u32, num(opts, "height", 1080) as u32);
    let runs = num(opts, "runs", 10).max(1);
    let wic = Wic::new().expect("WIC");
    let out = work_dir(opts).join("render.jpg");
    let mut times = Vec::new();
    let mut info = None;
    for _ in 0..runs {
        let t = Instant::now();
        info = Some(wic.render_fill(&src, w, h, &out, 95, 200).expect("подготовка"));
        times.push(t.elapsed());
    }
    let info = info.unwrap();
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    println!(
        "Исходник {}×{}, уменьшение при декодировании 1/{}, результат {w}×{h}, {:.0} КБ",
        info.width,
        info.height,
        info.decode_scale,
        size as f64 / 1024.0
    );
    report("Подготовка картинки", times);
}
