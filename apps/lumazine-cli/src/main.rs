//! Headless CLI for **LumaZine** (`lumazine-cli`).
#![forbid(unsafe_code)]

use clap::{Parser, Subcommand, ValueEnum};
use lumaprint_geom::SizeMm;
use lumazine_doc::{ZineGeometry, ZineProject};
use lumazine_engine::{ZineCommand, ZineSession};
use lumazine_grid::{BuiltinTemplate, PageSide, solve_spread_layout};
use lumazine_impose::{PrintPassKind, build_print_passes, impose_saddle_stitch};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(
    name = "lumazine-cli",
    version,
    about = "LumaZine — Fine-Art Photo Zine & Saddle-Stitch Booklet CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PassArg {
    CoverFront,
    CoverBack,
    InnerFronts,
    InnerBacks,
}

impl From<PassArg> for PrintPassKind {
    fn from(value: PassArg) -> Self {
        match value {
            PassArg::CoverFront => Self::CoverFront,
            PassArg::CoverBack => Self::CoverBack,
            PassArg::InnerFronts => Self::InnerFronts,
            PassArg::InnerBacks => Self::InnerBacks,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Creates a new `.lumazine` project file with 3-layer geometry and default cover/inner templates.
    New {
        /// Output `.lumazine` project path.
        file: PathBuf,
        /// Zine title.
        #[arg(long, default_value = "Untitled Zine")]
        title: String,
        /// Physical sheet size in landscape mm (`WxH`, or preset `A4`, `A3`, `A3+`).
        #[arg(long, default_value = "A4")]
        sheet: String,
        /// Trimmed single-page size in mm (`WxH`, e.g. `140x140` or `148x210`).
        #[arg(long, default_value = "140x140")]
        trim: String,
        /// Outer bleed in mm.
        #[arg(long, default_value_t = 2.0)]
        bleed: f64,
        /// Total logical page count (must be >= 4 and divisible by 4).
        #[arg(long, default_value_t = 12)]
        pages: usize,
    },
    /// Validates geometry, crop/fold mark space, gutter rules, and photo assignments.
    Validate { file: PathBuf },
    /// Prints the saddle-stitch imposition table and guided manual duplex passes.
    Impose { file: PathBuf },
    /// Renders all imposed sheets (front & back) to PNG files in `--out-dir`.
    RenderSheets {
        file: PathBuf,
        #[arg(long, default_value = "./out")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = 360)]
        dpi: u32,
    },
    /// Exports front & back duplex alignment calibration sheets to `--out-dir`.
    ExportCalibration {
        file: PathBuf,
        #[arg(long, default_value = "./calibration")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = 360)]
        dpi: u32,
    },
    /// Prints one side of the duplex calibration sheet on the inner paper (`--side 1` front,
    /// `--side 2` back; `--cover` on the cover paper; or the exact `lp` command with `--dry-run`).
    /// The back uses the project's duplex offset.
    PrintCalibration {
        file: PathBuf,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=2))]
        side: u8,
        #[arg(long)]
        cover: bool,
        #[arg(long)]
        printer: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Prints a specific manual duplex pass via CUPS (or prints the exact `lp` commands with `--dry-run`).
    Print {
        file: PathBuf,
        #[arg(long, value_enum)]
        pass: PassArg,
        #[arg(long)]
        printer: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
}

fn parse_size_spec(spec: &str) -> Result<SizeMm, String> {
    let up = spec.trim().to_ascii_uppercase();
    match up.as_str() {
        "A4" => Ok(SizeMm {
            width_mm: 297.0,
            height_mm: 210.0,
        }),
        "A3" => Ok(SizeMm {
            width_mm: 420.0,
            height_mm: 297.0,
        }),
        "A3+" | "SUPERB" => Ok(SizeMm {
            width_mm: 483.0,
            height_mm: 329.0,
        }),
        "A5" => Ok(SizeMm {
            width_mm: 148.0,
            height_mm: 210.0,
        }),
        _ => {
            let (w_s, h_s) = up
                .split_once('X')
                .ok_or_else(|| format!("invalid size '{spec}': expected WxH or A4/A3/A3+"))?;
            let w: f64 = w_s
                .trim()
                .parse()
                .map_err(|_| format!("invalid width in '{spec}'"))?;
            let h: f64 = h_s
                .trim()
                .parse()
                .map_err(|_| format!("invalid height in '{spec}'"))?;
            Ok(SizeMm {
                width_mm: w,
                height_mm: h,
            })
        }
    }
}

fn run() -> Result<(), String> {
    let cli = Cli::parse();
    match cli.command {
        Commands::New {
            file,
            title,
            sheet,
            trim,
            bleed,
            pages,
        } => {
            let sheet_size = parse_size_spec(&sheet)?;
            let trim_size = parse_size_spec(&trim)?;
            let geom =
                ZineGeometry::new(sheet_size, trim_size, bleed, 3.0).map_err(|e| e.to_string())?;
            let proj = ZineProject::new(title, geom, pages).map_err(|e| e.to_string())?;
            let mut session = ZineSession::new(proj);

            // Apply sensible default cover + inner templates
            session
                .execute(ZineCommand::ApplyPageTemplate {
                    spread_index: 0,
                    side: PageSide::Right,
                    template: BuiltinTemplate::CoverClassicTitle,
                })
                .map_err(|e| e.to_string())?;
            session
                .execute(ZineCommand::ApplyPageTemplate {
                    spread_index: 0,
                    side: PageSide::Left,
                    template: BuiltinTemplate::ColophonPage,
                })
                .map_err(|e| e.to_string())?;
            for spread_idx in 1..session.project.spreads.len() {
                session
                    .execute(ZineCommand::ApplyPageTemplate {
                        spread_index: spread_idx,
                        side: PageSide::Left,
                        template: BuiltinTemplate::SingleClassic,
                    })
                    .map_err(|e| e.to_string())?;
                session
                    .execute(ZineCommand::ApplyPageTemplate {
                        spread_index: spread_idx,
                        side: PageSide::Right,
                        template: BuiltinTemplate::SingleClassic,
                    })
                    .map_err(|e| e.to_string())?;
            }

            session.save_file(&file).map_err(|e| e.to_string())?;
            let fit = session.project.sheet_fit_report();
            println!(
                "Created '{}' ({} pages, trim {:.1}x{:.1} mm on {:.1}x{:.1} mm sheet, marks={:?})",
                file.display(),
                session.project.page_count,
                trim_size.width_mm,
                trim_size.height_mm,
                sheet_size.width_mm,
                sheet_size.height_mm,
                fit.recommended_marks
            );
        }
        Commands::Validate { file } => {
            let session = ZineSession::open_file(&file).map_err(|e| e.to_string())?;
            let p = &session.project;
            let fit = p.sheet_fit_report();
            println!(
                "Project: '{}' ({} pages, {} sheets)",
                p.title,
                p.page_count,
                p.page_count / 4
            );
            println!(
                "Geometry: sheet {:.1}x{:.1} mm | trim {:.1}x{:.1} mm (spread {:.1}x{:.1} mm) | bleed {:.1} mm",
                p.geometry.sheet_size.width_mm,
                p.geometry.sheet_size.height_mm,
                p.geometry.trim_size.width_mm,
                p.geometry.trim_size.height_mm,
                p.geometry.spread_size().width_mm,
                p.geometry.spread_size().height_mm,
                p.geometry.bleed_mm
            );
            println!(
                "Sheet Fit: fits={} | free margins X={:.1} mm, Y={:.1} mm | crop_marks={} | fold_marks={} | recommended={:?}",
                fit.fits_on_sheet,
                fit.free_margin_x_mm,
                fit.free_margin_y_mm,
                fit.crop_marks_fit,
                fit.fold_marks_fit,
                fit.recommended_marks
            );
            let mut gutter_warn_count = 0usize;
            for idx in 0..p.spreads.len() {
                if let Some(solved) = solve_spread_layout(p, idx) {
                    gutter_warn_count += solved.gutter_warnings.len();
                }
            }
            println!(
                "Center Spread: index {} (pages {}-{}) | Gutter Warnings: {}",
                p.center_spread_index(),
                p.spreads[p.center_spread_index()].left_page_number,
                p.spreads[p.center_spread_index()].right_page_number,
                gutter_warn_count
            );
        }
        Commands::Impose { file } => {
            let session = ZineSession::open_file(&file).map_err(|e| e.to_string())?;
            let sheets =
                impose_saddle_stitch(session.project.page_count).map_err(|e| e.to_string())?;
            println!(
                "Saddle-Stitch Imposition ({} pages -> {} sheets):",
                session.project.page_count,
                sheets.len()
            );
            for s in &sheets {
                let tag = if s.is_cover_sheet { "COVER" } else { "INNER" };
                println!(
                    "  Sheet {:02} [{tag}]: Front [p{:02} | p{:02}]  /  Back [p{:02} | p{:02}]",
                    s.sheet_index + 1,
                    s.front.left_page,
                    s.front.right_page,
                    s.back.left_page,
                    s.back.right_page
                );
            }
            let passes = build_print_passes(&session.project).map_err(|e| e.to_string())?;
            println!("\nGuided Manual Duplex Passes:");
            for pass in &passes {
                println!(
                    "  - {:?} ({} sheet side(s), cover_paper={})",
                    pass.kind,
                    pass.sheet_sides.len(),
                    pass.is_cover_paper
                );
            }
        }
        Commands::RenderSheets { file, out_dir, dpi } => {
            let session = ZineSession::open_file(&file).map_err(|e| e.to_string())?;
            let paths = session
                .render_all_sheets_to_dir(&out_dir, dpi)
                .map_err(|e| e.to_string())?;
            println!("Rendered {} sheet side(s) at {dpi} dpi:", paths.len());
            for p in paths {
                println!("  {}", p.display());
            }
        }
        Commands::ExportCalibration { file, out_dir, dpi } => {
            let session = ZineSession::open_file(&file).map_err(|e| e.to_string())?;
            let (front, back) = session
                .export_duplex_calibration_sheets(&out_dir, dpi)
                .map_err(|e| e.to_string())?;
            println!("Exported calibration sheets:");
            println!("  Front: {}", front.display());
            println!("  Back:  {}", back.display());
        }
        Commands::PrintCalibration {
            file,
            side,
            cover,
            printer,
            dry_run,
        } => {
            let mut session = ZineSession::open_file(&file).map_err(|e| e.to_string())?;
            session.refresh_printers();
            if let Some(q) = printer {
                session.project.print_setup.inner_paper.queue_name = q.clone();
                if let Some(ref mut cov) = session.project.print_setup.cover_paper {
                    cov.queue_name = q;
                }
            }
            let out = session
                .print_duplex_calibration(side == 2, cover, dry_run)
                .map_err(|e| e.to_string())?;
            println!("{out}");
        }
        Commands::Print {
            file,
            pass,
            printer,
            dry_run,
        } => {
            let mut session = ZineSession::open_file(&file).map_err(|e| e.to_string())?;
            session.refresh_printers();
            if let Some(q) = printer {
                session.project.print_setup.inner_paper.queue_name = q.clone();
                if let Some(ref mut cov) = session.project.print_setup.cover_paper {
                    cov.queue_name = q;
                }
            }
            let outputs = session
                .execute_print_pass(pass.into(), dry_run)
                .map_err(|e| e.to_string())?;
            for line in outputs {
                println!("{line}");
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
