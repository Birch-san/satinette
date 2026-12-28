//! `stitchctl` — command-line front end to the stitch engine.
//!
//! ```text
//! stitchctl convert design.svg -o design.jef        # format from the extension
//! stitchctl convert design.svg --format csv          # to stdout
//! stitchctl convert design.json -o design.jef        # a Design serialised as JSON
//! stitchctl design  design.svg                       # dump the parsed Design as JSON
//! stitchctl stats   design.svg                       # stitch/colour/size summary
//! ```

use emb_formats::{Format, WriteSettings};
use inkstitch_core::design::Design;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn load_design(path: &Path) -> Result<Design, String> {
    let mut design = load_design_raw(path)?;
    // objects carrying lettering (ours): lay out their text
    svg_input::lettering::attach(&mut design);
    Ok(design)
}

fn load_design_raw(path: &Path) -> Result<Design, String> {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("json") => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
        }
        _ => svg_input::load_svg_file(path).map_err(|e| format!("{}: {e}", path.display())),
    }
}

struct Args {
    command: String,
    input: PathBuf,
    output: Option<PathBuf>,
    format: Option<String>,
    knockout: bool,
    auto_order: bool,
    trim_jumps: Option<f64>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or("missing command")?;
    let mut input = None;
    let mut output = None;
    let mut format = None;
    let (mut knockout, mut auto_order) = (false, false);
    let mut trim_jumps = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "--output" => output = Some(PathBuf::from(it.next().ok_or("-o needs a path")?)),
            "-f" | "--format" => format = Some(it.next().ok_or("--format needs a value")?),
            "--knockout" => knockout = true,
            "--auto-order" => auto_order = true,
            "--trim-jumps" => trim_jumps = Some(it.next().and_then(|v| v.parse::<f64>().ok()).ok_or("--trim-jumps needs a length in mm")?),
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => input = Some(PathBuf::from(a)),
        }
    }
    Ok(Args { command, input: input.ok_or("missing input file")?, output, format, knockout, auto_order, trim_jumps })
}

fn run() -> Result<(), String> {
    let args = parse_args().map_err(|e| format!("{e}\n\nusage: stitchctl <convert|design|stats> INPUT [-o OUTPUT] [--format pes|dst|jef|exp|vp3|xxx|csv] [--knockout] [--auto-order] [--trim-jumps MM]"))?;
    let mut design = load_design(&args.input)?;
    design.metadata.knockout |= args.knockout;
    design.metadata.auto_order |= args.auto_order;
    if args.trim_jumps.is_some() {
        design.metadata.trim_jumps_longer_than_mm = args.trim_jumps;
    }

    match args.command.as_str() {
        "design" => {
            let json = serde_json::to_string_pretty(&design).map_err(|e| e.to_string())?;
            emit(args.output.as_deref(), json.as_bytes())
        }
        "stats" => {
            let started = std::time::Instant::now();
            let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
            let elapsed = started.elapsed();
            let (w, h) = plan.dimensions_mm();
            println!("objects:       {}", design.objects.len());
            println!("colour blocks: {}", plan.color_blocks.len());
            println!("stitches:      {}", plan.num_stitches());
            println!("trims:         {}", plan.num_trims());
            println!("stops:         {}", plan.num_stops());
            println!("jumps:         {}", plan.num_jumps());
            println!("size:          {w:.1} x {h:.1} mm");
            println!("thread:        {:.2} m", plan.estimated_thread_m());
            println!("generated in:  {:.1} ms", elapsed.as_secs_f64() * 1e3);
            for block in &plan.color_blocks {
                println!("  {}  {} stitches", block.color.hex(), block.len());
            }
            for issue in &issues {
                eprintln!("warning: {}: {}", issue.id, issue.message);
            }
            let prepared = inkstitch_core::prepare::prepare(&design);
            if let Some(summary) = &prepared.summary {
                println!("{summary}");
            }
            for (index, notes) in &prepared.notes {
                let o = &design.objects[*index];
                for n in notes {
                    println!("note: {} ({}): {n}", o.label.as_deref().unwrap_or(""), o.id);
                }
            }
            // what the engine made of each object ("How this is stitched")
            for r in inkstitch_core::elements::explain::explain_design(&design) {
                for e in &r.elements {
                    for n in e.notes.iter().chain(&e.warnings) {
                        if n.contains("image") {
                            println!("explain: {} [{}]: {n}", r.id, e.title);
                        }
                    }
                }
            }
            Ok(())
        }
        "convert" => {
            let ext = args
                .format
                .clone()
                .or_else(|| args.output.as_ref().and_then(|p| p.extension()).and_then(|e| e.to_str()).map(str::to_string))
                .ok_or("give --format or an output file with an extension")?;
            let format = Format::from_extension(&ext).ok_or_else(|| format!("unsupported format: {ext}"))?;
            let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
            for issue in &issues {
                eprintln!("warning: {}: {}", issue.id, issue.message);
            }
            if plan.num_stitches() == 0 {
                return Err("nothing to stitch: the design produced no stitches".into());
            }
            let bytes = emb_formats::write_plan(&plan, &design, format, &WriteSettings::default()).map_err(|e| e.to_string())?;
            emit(args.output.as_deref(), &bytes)
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn emit(output: Option<&Path>, bytes: &[u8]) -> Result<(), String> {
    match output {
        Some(path) => std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display())),
        None => std::io::stdout().write_all(bytes).map_err(|e| e.to_string()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stitchctl: {e}");
            ExitCode::FAILURE
        }
    }
}
