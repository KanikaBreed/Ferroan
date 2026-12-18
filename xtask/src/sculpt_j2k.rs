// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `sculpt-j2k generate` and `sculpt-j2k verify`: the Q140 (P3.10b) sculpt
//! JPEG 2000 compare, the row's blocking evidence, as one runnable command.
//!
//! The command drives `tools/sculpt-j2k-oracle`, which decodes with the pin's
//! own CoreJ2K through the `Meshmerizer.cs` 669-684 cold-cache path, and decodes
//! the same bytes here with `pnj2k` 0.3.0, the codec D159 chose
//! (`docs/decisions/D159-the-jpeg-2000-codec.md`). It compares the two full RGB
//! planes sample for sample against the criterion the P3.10b row itself states:
//! the decoded samples must match, and a difference blocks the row until a
//! decoder matches. No tolerance is applied here. A stream whose samples differ
//! is recorded as divergent with its signed counts, its histogram and its
//! maximum, so the recording carries the blocking evidence instead of a verdict
//! this item could not grant itself, and the summary says `blocked`. Whether a
//! measured divergence of one sample is tolerable is a change to that criterion
//! and belongs to a separate item, approved separately, with a committed artifact
//! of the approval;
//! `docs/decisions/D-Q140-the-lossy-sculpt-tolerance.md` records what it needs.
//!
//! Two stream sets are compared. The three preset codestreams are not in the
//! pin: the oracle encodes the repository's standard 64x64 sculpt pattern under
//! CoreJ2K's `ForLossless`, `ForBalanced` and `ForHighQuality` presets, and this
//! module rebuilds the same pattern and checks its digest against the one the
//! oracle prints, so both sides start from one bitmap and only the decoder
//! differs. The other set is the pin's own 51 stock `TexturesAssetSet` textures,
//! read from the checkout and never copied into this repository.
//!
//! Every size that comes from outside is bounded before it is read or decoded:
//! a codestream's length is checked against [`MAX_CODESTREAM_BYTES`] before the
//! file is read, the stock directory's entry count against [`MAX_STOCK_FILES`],
//! the canvas the codestream declares against [`MAX_CANVAS_SAMPLES`] before the
//! parse allocates, the oracle's hex plane against the geometry the codestream
//! itself declares, and `pnj2k`'s allocation against [`pnj2k::Limits`] built
//! from the probed width, height and area. The three refusals carry a limit id
//! each and report the hit through `ferroan_diag`:
//! [`ferroan_diag::SCULPT_J2K_CODESTREAM_BYTES`],
//! [`ferroan_diag::SCULPT_J2K_STOCK_FILES`] and
//! [`ferroan_diag::SCULPT_J2K_CANVAS_SAMPLES`], each holding its own file under
//! `docs/limits/`. `pnj2k::Limits` is built from the same probe as the canvas
//! check, so on its own it refuses nothing; the ceiling over the declaration is
//! what bounds the allocation, and the probe-then-limit shape is the one
//! `crates/ferroan-modules/src/draw/codestream.rs` already uses for this
//! decoder. The hex plane's length is not a capacity but a correctness check —
//! the plane has to be exactly what the codestream itself declares.
//!
//! It is not part of `cargo xtask check`, whose job has no .NET SDK, and no CI
//! job runs it either — not for want of either prerequisite, since the live
//! runner installs the SDK, checks out the pinned references and exports
//! `FERROAN_REF`, and the live workflow already runs `cargo xtask asset verify`,
//! a C# oracle over the same checkouts, which `main.rs`'s comment on that task
//! says the live workflow runs. No step there names this command, and the two
//! scenario jobs that run the oracles are skipped on the `pull_request` event.
//! `tools/sculpt-j2k-oracle/README.md` names the run, and
//! `docs/testing/oracles/sculpt-j2k-oracle.md` states the gap and what would
//! close it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sha2::{Digest, Sha256};

/// The tool directory, its project file and its fixture directory.
const TOOL: &str = "sculpt-j2k";
const PROJECT: &str = "tools/sculpt-j2k-oracle/SculptJ2kOracle.csproj";
const FIXTURES: &str = "sculpt-j2k";

/// The stock texture directory inside the pin's checkout, relative to it.
const TEXTURES: &str = "Source/OpenSim.Services.InventoryService/AppData/assets/TexturesAssetSet";

/// The three presets the oracle encodes, in the order the record names them.
const PRESETS: [&str; 3] = ["lossless", "balanced", "highquality"];

/// The pattern's size: the size a 64x64 sculpt map reads without resizing.
const PATTERN_WIDTH: u32 = 64;
const PATTERN_HEIGHT: u32 = 64;

/// The largest codestream this command reads, checked before the file is read
/// and reported under [`ferroan_diag::SCULPT_J2K_CODESTREAM_BYTES`]. The pin's
/// largest stock texture is 45,583 bytes and the presets run to 4,117.
const MAX_CODESTREAM_BYTES: u64 = 64 * 1024 * 1024;

/// The largest number of stock files this command decodes in one run, reported
/// under [`ferroan_diag::SCULPT_J2K_STOCK_FILES`]. The pin ships 51; the
/// ceiling is a refusal on a directory that grew, not a target.
const MAX_STOCK_FILES: usize = 512;

/// The largest canvas one codestream may declare, in samples, checked against
/// the probe before the parse allocates and reported under
/// [`ferroan_diag::SCULPT_J2K_CANVAS_SAMPLES`]. The decoded plane is this many
/// samples by three or four components, so the ceiling bounds the allocation at
/// 64 MiB — the same figure as the compressed ceiling above. The row's largest
/// stream is 512x512, 262,144 samples, and a sculpt map is 64x64, so the
/// ceiling refuses a declaration that grew or was never an image rather than a
/// stream anyone ships. A per-side ceiling adds nothing once the area is
/// bounded: a 1x16,777,216 declaration allocates what 4096x4096 does.
const MAX_CANVAS_SAMPLES: u64 = 4096 * 4096;

// No tolerance is applied. The P3.10b row's own criterion is that the decoded
// pixels match, and "if the pixels differ, the row blocks until a decoder
// matches"; whether a measured divergence of one sample is tolerable is a
// change to that criterion, and a change to a row's criterion is not this
// item's to make from inside the item. The measurement is recorded as the
// blocking evidence it is, and docs/decisions/D-Q140-the-lossy-sculpt-tolerance.md
// records what a separate, separately approved item would need.

const RESULTS: &str = "results.tsv";
const SUMMARY: &str = "summary.txt";

// The oracle's canvas bound is hand-written parsing of a header it reads before
// a decoder allocates, and a bound nothing exercises is a bound nobody has seen
// refuse. These are the committed cases it is witnessed with: the oracle's
// `refusals` step runs them through the same `RequireDeclaredCanvas` the decode
// path calls, and both modes require its report to match `expected.txt` byte for
// byte, so a probe that stopped refusing, one that started refusing everything,
// and one that refused a case for the wrong reason each fail the run.
const PROBE_CASES: &str = "probe-cases";
const PROBE_EXPECTED: &str = "expected.txt";
const PROBE_REPORT: &str = "refusals.txt";

/// Append one formatted line to a recording. `write!` onto a `String` cannot
/// fail, and this keeps every call site from carrying a conversion its error
/// type does not have.
macro_rules! record {
    ($out:expr, $($arg:tt)*) => {
        write!($out, $($arg)*)
            .map_err(|error| format!("could not build the recording: {error}"))
    };
}

/// The two verdicts a row can carry. A row whose samples differ is divergent,
/// which is what the P3.10b row blocks on; nothing here grades it as a pass.
const VERDICT_EXACT: &str = "exact";
const VERDICT_DIVERGENT: &str = "divergent";

pub fn generate() -> ExitCode {
    run(true)
}

pub fn verify() -> ExitCode {
    run(false)
}

fn run(writing: bool) -> ExitCode {
    match inner(writing) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sculpt-j2k: {error}");
            ExitCode::FAILURE
        }
    }
}

fn inner(writing: bool) -> Result<(), String> {
    let root = crate::repo_root();
    let reference = crate::http_oracle::reference_root()?;
    let revision = crate::http_oracle::pinned_and_checked(&root, &reference)?;
    let action = if writing { "generate" } else { "verify" };
    println!("sculpt-j2k: {action} against {revision}");

    let artifacts = root.join(format!(".scratch/{TOOL}-oracle/artifacts"));
    let work = root.join(format!(".scratch/{TOOL}-oracle/work"));
    let stock = work.join("stock");
    for dir in [&artifacts, &work, &stock] {
        fs::create_dir_all(dir)
            .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    }
    let project = root.join(PROJECT);

    // One build, then the three oracle steps: the canvas bound's own witness over
    // the committed cases, the presets it encodes and decodes, and the cold
    // decode of the pin's own stock textures.
    dotnet(&root, &project, &artifacts, "build", &[])?;

    // The bound's witness comes first, ahead of the measurement it guards: a
    // probe that stopped refusing an over-ceiling declaration would let the run
    // allocate what the ceiling exists to stop, and this is where that is caught
    // rather than at the point some stream happens to declare a large canvas.
    let cases = probe_refusals(&root, &project, &artifacts, &work)?;
    println!("sculpt-j2k: the canvas probe answered {cases} committed cases as recorded");
    dotnet(
        &root,
        &project,
        &artifacts,
        "run",
        &["presets".to_owned(), work.display().to_string()],
    )?;

    // The pattern both sides start from: the oracle encodes it, this module
    // rebuilds it, and the two digests must be the same bitmap.
    let presets_text = fs::read_to_string(work.join("presets.txt"))
        .map_err(|error| format!("could not read presets.txt: {error}"))?;
    let pattern_sha = field(&presets_text, "pattern_rgb_sha256")?;
    let own_sha = sha256_upper(&pattern_rgb());
    if own_sha != pattern_sha {
        return Err(format!(
            "the two sides do not start from one bitmap: the oracle's pattern is \
             {pattern_sha}, this module rebuilds {own_sha}"
        ));
    }
    println!(
        "sculpt-j2k: pattern {PATTERN_WIDTH}x{PATTERN_HEIGHT} rgb sha256 {own_sha} on both sides"
    );

    let mut rows: Vec<Row> = Vec::new();
    for name in PRESETS {
        rows.push(compare(
            "preset",
            name,
            &read_bounded(&work.join(format!("{name}.jp2")))?,
            &work.join(format!("{name}.cs.rgba.hex")),
        )?);
    }

    // The preset's class is cross-checked against the encoder preset that wrote
    // it, which comes from the C# side and not from `pnj2k`: the row compares one
    // lossless and one lossy sculpt, so a stream carrying the wrong class would
    // be recorded against the wrong expectation, and a decoder reading a
    // reversible transform as irreversible fails here rather than in the fixture.
    // The stock textures have no encoder name to check against; their class is
    // pinned by the fixture's own `lossless` column, so a decoder change fails
    // `verify`. The direction that risk runs in is the strict one: a stream read
    // as the wrong class keeps its measured counts and moves in verdict, because
    // only zero differing samples is exact.
    for row in rows.iter().filter(|row| row.set == "preset") {
        let named_lossless = row.name == "lossless";
        if row.lossless != named_lossless {
            return Err(format!(
                "the {} preset probes as {}, but the encoder preset that wrote it is {}",
                row.name,
                if row.lossless {
                    "the reversible 5/3 transform"
                } else {
                    "the irreversible 9/7 transform"
                },
                if named_lossless { "lossless" } else { "lossy" }
            ));
        }
    }

    let textures = stock_dir(&reference)?;
    let mut args = vec!["decode".to_owned(), stock.display().to_string()];
    args.extend(textures.iter().map(|path| path.display().to_string()));
    dotnet(&root, &project, &artifacts, "run", &args)?;
    for path in &textures {
        let name = file_stem(path)?;
        rows.push(compare(
            "stock",
            &name,
            &read_bounded(path)?,
            &stock.join(format!("{name}.cs.rgba.hex")),
        )?);
    }

    // The row closes on full pixel planes from the compressed bytes, so a decode
    // that did not reach complete is not a measurement of the plane at all:
    // refuse the run rather than record it, however the samples it did produce
    // compared. Every stream in the recorded set reaches complete; the count
    // stays in the fixture as the record of that.
    let incomplete: Vec<&str> = rows
        .iter()
        .filter(|row| !row.reach_complete)
        .map(|row| row.name.as_str())
        .collect();
    if !incomplete.is_empty() {
        return Err(format!(
            "{} of {} streams did not decode to a complete reach, so their planes are not the full planes the row asks for: {}",
            incomplete.len(),
            rows.len(),
            incomplete.join(", ")
        ));
    }

    // There is no rule gate here any more, and that is the point rather than an
    // omission: the row's criterion is that the pixels match, a measured
    // divergence does not meet it, and what a divergence means for the row is
    // for the row's owner to decide. So a divergent stream is recorded, with
    // its counts and its maximum, as the blocking evidence, and the summary
    // says `blocked` instead of grading it. What still refuses a recording is
    // anything that would make the measurement itself wrong: a stream that did
    // not decode to a complete reach, above, and the size ceilings before it.

    let results = results_tsv(&rows)?;
    let summary = summary_text(&revision, &root, &presets_text, &own_sha, &rows)?;
    let dir = root.join("fixtures").join(FIXTURES);
    if writing {
        fs::create_dir_all(&dir)
            .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
        fs::write(dir.join(RESULTS), &results)
            .map_err(|error| format!("could not write {RESULTS}: {error}"))?;
        fs::write(dir.join(SUMMARY), &summary)
            .map_err(|error| format!("could not write {SUMMARY}: {error}"))?;
        println!("sculpt-j2k: wrote fixtures/{FIXTURES}/{RESULTS} and {SUMMARY}");
    } else {
        for (name, fresh) in [(RESULTS, results.as_str()), (SUMMARY, summary.as_str())] {
            let path = dir.join(name);
            let committed = fs::read_to_string(&path)
                .map_err(|error| format!("could not read {}: {error}", path.display()))?;
            if committed != fresh {
                return Err(format!(
                    "{name} differs from the committed fixture: {}",
                    first_difference(&committed, fresh)
                ));
            }
        }
        println!("sculpt-j2k: verify passed, both fixtures reproduce byte for byte");
    }
    print!("{summary}");
    Ok(())
}

/// Build the tool and run one of its two steps, as `access_oracle` runs an
/// oracle: the artifacts path keeps the build out of the repository tree, and
/// one MSBuild node avoids the `deps.json` race the other oracles hit.
fn dotnet(
    root: &Path,
    project: &Path,
    artifacts: &Path,
    action: &str,
    program_args: &[String],
) -> Result<(), String> {
    let mut command = crate::dotnet_ci::command("dotnet");
    crate::dotnet_ci::shield(&mut command);
    command.current_dir(root).arg(action);
    if action == "run" {
        command.arg("--project").arg(project);
    } else {
        command.arg(project);
    }
    command
        .arg("-c")
        .arg("Release")
        .arg("--verbosity")
        .arg("minimal")
        .arg("-p:UseArtifactsOutput=true")
        .arg("-p:GeneratePackageOnBuild=false")
        .arg("-p:ContinuousIntegrationBuild=true")
        .arg("-p:UseSharedCompilation=false")
        .arg(crate::dotnet_ci::CLOUD_BUILD_VERSION_VARS_OFF)
        .arg(format!("-p:ArtifactsPath={}", artifacts.display()));
    if action == "run" {
        command.arg("--no-build");
    } else {
        command.arg("-m:1");
    }
    if !program_args.is_empty() {
        command.arg("--");
        command.args(program_args);
    }
    let shown = project.strip_prefix(root).unwrap_or(project).display();
    if program_args.is_empty() {
        println!("$ dotnet {action} -c Release {shown}");
    } else {
        println!(
            "$ dotnet {action} -c Release {shown} -- {}",
            program_args
                .first()
                .map_or(String::new(), |first| first.clone())
        );
    }
    let status = command
        .status()
        .map_err(|error| format!("could not run dotnet (the .NET SDK is required): {error}"))?;
    if !status.success() {
        return Err(format!("dotnet {action} {shown} exited with {status}"));
    }
    Ok(())
}

/// Run the oracle's canvas probe over the committed cases and require its report
/// to match the expectation committed beside them, returning how many cases the
/// report holds.
///
/// The cases are inputs and not recordings: they exist so the bound they
/// exercise has a witness in the tree, and the recording is [`PROBE_EXPECTED`],
/// which the report is held to. Only a `.j2k` or a `.jp2` file is a case, so the
/// expectation sitting beside them is not read as one.
fn probe_refusals(
    root: &Path,
    project: &Path,
    artifacts: &Path,
    work: &Path,
) -> Result<usize, String> {
    let dir = root.join("fixtures").join(FIXTURES).join(PROBE_CASES);
    let entries =
        fs::read_dir(&dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    let mut cases: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("could not list {}: {error}", dir.display()))?
            .path();
        if path
            .extension()
            .is_some_and(|ext| ext == "j2k" || ext == "jp2")
        {
            cases.push(path);
        }
    }
    // The oracle reports in the order it is given, so both sides agree on it.
    cases.sort();
    if cases.is_empty() {
        return Err(format!(
            "{} holds no case, so the canvas bound has no witness",
            dir.display()
        ));
    }

    let report_dir = work.join("probe");
    fs::create_dir_all(&report_dir)
        .map_err(|error| format!("could not create {}: {error}", report_dir.display()))?;
    let mut args = vec!["refusals".to_owned(), report_dir.display().to_string()];
    for path in &cases {
        args.push(path.display().to_string());
    }
    dotnet(root, project, artifacts, "run", &args)?;

    let fresh = fs::read_to_string(report_dir.join(PROBE_REPORT))
        .map_err(|error| format!("could not read {PROBE_REPORT}: {error}"))?;
    let expected_path = dir.join(PROBE_EXPECTED);
    let expected = fs::read_to_string(&expected_path)
        .map_err(|error| format!("could not read {}: {error}", expected_path.display()))?;
    if fresh != expected {
        return Err(format!(
            "the canvas probe's report differs from {}: {}",
            expected_path.display(),
            first_difference(&expected, &fresh)
        ));
    }
    Ok(cases.len())
}

/// The pin's stock texture directory: sorted, bounded, and every file's length
/// checked before this command reads it.
fn stock_dir(reference: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = reference.join("OpenSim-Tranquillity").join(TEXTURES);
    let entries =
        fs::read_dir(&dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("could not list {}: {error}", dir.display()))?
            .path();
        if path.extension().is_some_and(|ext| ext == "j2c") {
            paths.push(path);
        }
    }
    paths.sort();
    if paths.is_empty() {
        return Err(format!("{} holds no .j2c file", dir.display()));
    }
    if paths.len() > MAX_STOCK_FILES {
        ferroan_diag::refuse(
            ferroan_diag::SCULPT_J2K_STOCK_FILES,
            ferroan_diag::Kind::Hard,
            MAX_STOCK_FILES as u64,
            paths.len() as u64,
            TOOL,
        );
        return Err(format!(
            "{} holds {} .j2c files, over the {} this command decodes ({})",
            dir.display(),
            paths.len(),
            MAX_STOCK_FILES,
            ferroan_diag::SCULPT_J2K_STOCK_FILES
        ));
    }
    for path in &paths {
        codestream_bytes(path, MAX_CODESTREAM_BYTES)?;
    }
    println!("sculpt-j2k: {} stock textures from the pin", paths.len());
    Ok(paths)
}

/// One stream's measurements, one row of `results.tsv`.
struct Row {
    set: &'static str,
    name: String,
    bytes: u64,
    sha256: String,
    lossless: bool,
    width: u32,
    height: u32,
    components: u16,
    samples: usize,
    strict: String,
    parse_warnings: String,
    decode_warnings: String,
    reach_complete: bool,
    cs_plane_sha256: String,
    pj_plane_sha256: String,
    all_match: bool,
    diffs: usize,
    max_abs_delta: i64,
    histogram: String,
    /// The signed sides of [`Self::histogram`], carried as numbers from
    /// [`measure`] because the headline totals are built from them. They are
    /// not columns: [`Self::histogram`] already records the same counts per
    /// delta, and the fixture's shape stays as the recording's readers know it.
    negative: usize,
    positive: usize,
    first_diff: String,
    verdict: String,
}

/// Decode one codestream with `pnj2k` and compare its RGB plane with the
/// CoreJ2K plane the oracle wrote for it.
fn compare(set: &'static str, name: &str, bytes: &[u8], plane_path: &Path) -> Result<Row, String> {
    let info = pnj2k::probe(bytes)
        .map_err(|error| format!("{name}: the codestream does not probe: {error}"))?;
    if info.width == 0 || info.height == 0 {
        return Err(format!(
            "{name}: the codestream declares {}x{}",
            info.width, info.height
        ));
    }
    let components = usize::from(info.components);
    if components != 3 && components != 4 {
        return Err(format!("{name}: {components} components, not 3 or 4"));
    }

    let area = canvas(info.width, info.height, name)?;

    // The declared geometry bounds the allocation only once a ceiling sits over
    // the declaration itself: `pnj2k::Limits` is built from the same probe, so
    // on its own it refuses nothing. The shape is the one
    // `crates/ferroan-modules/src/draw/codestream.rs` uses for this crate, with
    // the ceiling the probe cannot supply.
    let limits = pnj2k::Limits::default()
        .max_width(info.width)
        .max_height(info.height)
        .max_area(area);

    // The strict parse is recorded, not required: one stock file's comment
    // marker carries a wrong length and only the Lenient parse recovers it.
    let strict = match pnj2k::Codestream::parse(bytes, pnj2k::Mode::Strict) {
        Ok(_) => "ok".to_owned(),
        Err(_) => "error".to_owned(),
    };
    let codestream = pnj2k::Codestream::parse_with_limits(bytes, pnj2k::Mode::Lenient, limits)
        .map_err(|error| format!("{name}: the Lenient parse failed: {error}"))?;
    let mut decoder = pnj2k::Decoder::new();
    let image = decoder
        .decode(&codestream, bytes, &pnj2k::DecodeRequest::new())
        .map_err(|error| format!("{name}: the decode failed: {error}"))?;
    let pixels = image
        .as_u8()
        .ok_or_else(|| format!("{name}: the decode gave 16-bit pixels, not 8-bit"))?;
    if image.width() != info.width || image.height() != info.height {
        return Err(format!(
            "{name}: pnj2k decoded {}x{}, the codestream declares {}x{}",
            image.width(),
            image.height(),
            info.width,
            info.height
        ));
    }
    let declared = image.width() as usize * image.height() as usize * components;
    if pixels.len() != declared {
        return Err(format!(
            "{name}: pnj2k gave {} samples, the geometry declares {declared}",
            pixels.len()
        ));
    }
    let pj_rgb = drop_alpha(pixels, components);

    // The CoreJ2K side, bounded by the same declared geometry: the oracle's
    // plane is RGBA whatever the codestream's component count is.
    let cs_rgba = read_plane(plane_path, image.width(), image.height())?;
    let cs_rgb = drop_alpha(&cs_rgba, 4);
    if cs_rgb.len() != pj_rgb.len() {
        return Err(format!(
            "{name}: the two planes hold {} and {} RGB samples",
            pj_rgb.len(),
            cs_rgb.len()
        ));
    }

    let measurement = measure(&pj_rgb, &cs_rgb, info.width);
    let verdict = pixel_verdict(measurement.diffs);

    Ok(Row {
        set,
        name: name.to_owned(),
        bytes: u64::try_from(bytes.len())
            .map_err(|_| format!("{name}: the codestream length does not fit a u64"))?,
        sha256: sha256_upper(bytes),
        lossless: info.reversible,
        width: info.width,
        height: info.height,
        components: info.components,
        samples: pj_rgb.len(),
        strict,
        parse_warnings: warnings(codestream.warnings()),
        decode_warnings: warnings(image.warnings()),
        reach_complete: image.reach().is_complete(),
        cs_plane_sha256: sha256_upper(&cs_rgb),
        pj_plane_sha256: sha256_upper(&pj_rgb),
        all_match: measurement.diffs == 0,
        diffs: measurement.diffs,
        max_abs_delta: measurement.max_abs_delta,
        negative: measurement.negative,
        positive: measurement.positive,
        histogram: measurement.histogram,
        first_diff: measurement.first_diff,
        verdict: verdict.to_owned(),
    })
}

/// What one stream's two planes measured: the counts, the signed histogram and
/// the first difference, each already in the form the fixture records.
struct Measurement {
    diffs: usize,
    max_abs_delta: i64,
    histogram: String,
    /// How many differing samples `pnj2k` read below and above CoreJ2K's.
    /// Numbers carried out of the walk rather than read back out of
    /// [`Self::histogram`]: the headline totals the recording quotes are built
    /// from them, and a histogram string that stopped parsing would otherwise
    /// drop those samples from a total silently and then reproduce the wrong
    /// total byte for byte, because `verify` re-runs this same code. A sample
    /// counts on exactly one side, so the two sum to [`Self::diffs`].
    negative: usize,
    positive: usize,
    first_diff: String,
}

/// The per-sample comparison, pure and over two planes rather than over a
/// decoder's output. It is factored out because `generate` writes the recording
/// and `verify` re-checks it with the same code, so a defect here would record
/// itself and then reproduce, and `verify` needs the .NET SDK and the pinned
/// checkout and is not part of `cargo xtask check`: without this the counts the
/// closure rests on would be witnessed nowhere a test run reaches. The caller
/// has already required the two planes to hold the same number of RGB samples,
/// so the walk cannot stop silently at the shorter one.
fn measure(pj_rgb: &[u8], cs_rgb: &[u8], width: u32) -> Measurement {
    let mut diffs = 0usize;
    let mut max_abs_delta: i64 = 0;
    let mut hist: BTreeMap<i16, usize> = BTreeMap::new();
    let mut first: Option<(usize, u8, u8)> = None;
    for (index, (pnj2k_value, corej2k_value)) in pj_rgb.iter().zip(cs_rgb.iter()).enumerate() {
        if pnj2k_value == corej2k_value {
            continue;
        }
        diffs += 1;
        let delta = i16::from(*pnj2k_value) - i16::from(*corej2k_value);
        *hist.entry(delta).or_default() += 1;
        if i64::from(delta.unsigned_abs()) > max_abs_delta {
            max_abs_delta = i64::from(delta.unsigned_abs());
        }
        if first.is_none() {
            first = Some((index, *corej2k_value, *pnj2k_value));
        }
    }

    let histogram = if hist.is_empty() {
        "-".to_owned()
    } else {
        hist.iter()
            .map(|(delta, count)| format!("{delta:+}x{count}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let first_diff = match first {
        None => "-".to_owned(),
        Some((index, corej2k_value, pnj2k_value)) => {
            // The index is into the RGB plane, so a pixel is three samples and
            // the channel is the sample's place inside it.
            let x = (index / 3) as u32 % width;
            let y = (index / 3) as u32 / width;
            let channel = ["R", "G", "B"][index % 3];
            format!(
                "sample {index} (x {x}, y {y}, {channel}): CoreJ2K {corej2k_value} pnj2k {pnj2k_value} delta {:+}",
                i16::from(pnj2k_value) - i16::from(corej2k_value)
            )
        }
    };

    // The signed sides of the same histogram, as numbers. `delta` is only ever
    // recorded for a pair of samples that differ, so it is never zero and the
    // two counts partition `diffs`.
    let negative = hist
        .iter()
        .filter(|(delta, _)| **delta < 0)
        .map(|(_, count)| *count)
        .sum();
    let positive = hist
        .iter()
        .filter(|(delta, _)| **delta > 0)
        .map(|(_, count)| *count)
        .sum();

    Measurement {
        diffs,
        max_abs_delta,
        histogram,
        negative,
        positive,
        first_diff,
    }
}

/// The verdict one stream's measurement carries, as a pure function of the
/// differing-sample count so the criterion the row states is tested where the
/// test suite runs: `cargo xtask sculpt-j2k verify` needs the .NET SDK and the
/// pinned checkout and is not part of `cargo xtask check`, so without this a
/// change to the criterion would leave `cargo test` green while every recorded
/// verdict changed. The row's criterion is that the decoded samples match, so a
/// stream that differs is divergent whatever the lossless flag or the maximum
/// says, and both ride along in the row as the measurement of how far it
/// diverges.
fn pixel_verdict(diffs: usize) -> &'static str {
    if diffs == 0 {
        VERDICT_EXACT
    } else {
        VERDICT_DIVERGENT
    }
}

/// The repository's standard 64x64 sculpt pattern, as
/// `tools/jolt-config-oracle/SculptOracle.cs` 130-144 builds it and as
/// `crates/ferroan-physics/src/sculpt.rs`'s test image does: interleaved R, G,
/// B, row major.
fn pattern_rgb() -> Vec<u8> {
    let mut rgb = Vec::with_capacity(PATTERN_WIDTH as usize * PATTERN_HEIGHT as usize * 3);
    for y in 0..PATTERN_HEIGHT {
        for x in 0..PATTERN_WIDTH {
            rgb.push(((x * 17 + y * 3) & 255) as u8);
            rgb.push(((y * 13 + 40) & 255) as u8);
            rgb.push(((x * 5 + y * 7 + 9) & 255) as u8);
        }
    }
    rgb
}

/// Drop the alpha of an interleaved plane, keeping R, G, B: the samples
/// `SculptMap.cs` 108-116 reads and the only ones this comparison covers.
fn drop_alpha(interleaved: &[u8], components: usize) -> Vec<u8> {
    if components == 3 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks(4)
        .flat_map(|pixel| pixel.iter().take(3).copied())
        .collect()
}

/// Read the oracle's hex plane, bounding it by the declared geometry before the
/// text is read and the bytes allocated.
fn read_plane(path: &Path, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let declared = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| format!("{}: the plane geometry does not fit", path.display()))?;
    let hex_len = declared
        .checked_mul(2)
        .ok_or_else(|| format!("{}: the plane is too large to encode", path.display()))?;
    let len = fs::metadata(path)
        .map_err(|error| format!("could not stat {}: {error}", path.display()))?
        .len();
    if len
        > u64::try_from(hex_len + 1)
            .map_err(|_| format!("{}: the plane is too large", path.display()))?
    {
        return Err(format!(
            "{} is {len} bytes, over the {} a {width}x{height} RGBA plane can hold",
            path.display(),
            hex_len + 1
        ));
    }
    let text = fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let text = text.trim_end();
    if text.len() != hex_len {
        return Err(format!(
            "{} holds {} hex characters, {} a {width}x{height} RGBA plane needs",
            path.display(),
            text.len(),
            hex_len
        ));
    }
    let mut out = Vec::with_capacity(declared);
    for pair in text.as_bytes().chunks(2) {
        // `text.len()` equals `hex_len`, an even number checked above, so every
        // chunk holds two characters; the guard refuses a short last one.
        let [high, low] = pair else {
            return Err(format!(
                "{}: the last hex pair is incomplete",
                path.display()
            ));
        };
        out.push(nibble(*high, path)? * 16 + nibble(*low, path)?);
    }
    Ok(out)
}

/// One hex digit of either case, refusing anything that is not one.
fn nibble(byte: u8, path: &Path) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(format!(
            "{}: {} is not a hex digit",
            path.display(),
            byte as char
        )),
    }
}

/// Read a codestream, bounding its length before the bytes are read.
fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    codestream_bytes(path, MAX_CODESTREAM_BYTES)?;
    fs::read(path).map_err(|error| format!("could not read {}: {error}", path.display()))
}

/// One codestream's length against the ceiling, before its bytes are read.
/// `limit` is a parameter so a test can trip the refusal on a small file; both
/// production call sites pass [`MAX_CODESTREAM_BYTES`]. The hit is reported
/// under [`ferroan_diag::SCULPT_J2K_CODESTREAM_BYTES`] and the refusal names
/// the id, so the readout survives the run that produced it.
fn codestream_bytes(path: &Path, limit: u64) -> Result<u64, String> {
    let len = fs::metadata(path)
        .map_err(|error| format!("could not stat {}: {error}", path.display()))?
        .len();
    if len > limit {
        ferroan_diag::refuse(
            ferroan_diag::SCULPT_J2K_CODESTREAM_BYTES,
            ferroan_diag::Kind::Hard,
            limit,
            len,
            TOOL,
        );
        return Err(format!(
            "{} is {len} bytes, over the {limit} byte ceiling ({})",
            path.display(),
            ferroan_diag::SCULPT_J2K_CODESTREAM_BYTES
        ));
    }
    Ok(len)
}

/// The canvas one codestream declares, against its ceiling, before the parse
/// allocates. `pnj2k::Limits` is built from the same probe, so without this the
/// declared size would bound nothing: a stream declaring a large canvas inside
/// the compressed ceiling would drive the decoder to allocate far more than that
/// ceiling suggests, before any sample was compared and long before
/// `read_plane` could hold the geometry to the oracle's.
fn canvas(width: u32, height: u32, name: &str) -> Result<u64, String> {
    // Both operands are u32, so the product fits a u64 and cannot overflow.
    let area = u64::from(width) * u64::from(height);
    if area > MAX_CANVAS_SAMPLES {
        ferroan_diag::refuse(
            ferroan_diag::SCULPT_J2K_CANVAS_SAMPLES,
            ferroan_diag::Kind::Hard,
            MAX_CANVAS_SAMPLES,
            area,
            TOOL,
        );
        return Err(format!(
            "{name}: the codestream declares {width}x{height}, {area} samples, over the {MAX_CANVAS_SAMPLES} a plane may declare ({})",
            ferroan_diag::SCULPT_J2K_CANVAS_SAMPLES
        ));
    }
    Ok(area)
}

fn file_stem(path: &Path) -> Result<String, String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| format!("{} has no file name", path.display()))
}

fn warnings(list: &[pnj2k::Warning]) -> String {
    if list.is_empty() {
        return "none".to_owned();
    }
    format!("{list:?}")
}

fn sha256_upper(data: &[u8]) -> String {
    format!("{:X}", Sha256::digest(data))
}

/// Read one `key value` line out of a file the oracle wrote.
fn field(text: &str, key: &str) -> Result<String, String> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let rest = rest.trim_start();
            if !rest.is_empty() {
                return Ok(rest.to_owned());
            }
        }
    }
    Err(format!("the oracle's summary holds no {key} line"))
}

const HEADER: &str = "set\tname\tbytes\tsha256\tlossless\tw\th\tcomps\tsamples\tstrict\tparse_warnings\tdecode_warnings\treach_complete\tcs_plane_sha256\tpj_plane_sha256\tall_match\tdiffs\tmax_abs_delta\thistogram\tfirst_diff\tverdict";

fn results_tsv(rows: &[Row]) -> Result<String, String> {
    let mut out = String::from(HEADER);
    out.push('\n');
    for row in rows {
        let mut line = String::new();
        write!(
            line,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.set,
            row.name,
            row.bytes,
            row.sha256,
            if row.lossless { "yes" } else { "no" },
            row.width,
            row.height,
            row.components,
            row.samples,
            row.strict,
            row.parse_warnings,
            row.decode_warnings,
            if row.reach_complete { "yes" } else { "no" },
            row.cs_plane_sha256,
            row.pj_plane_sha256,
            if row.all_match { "yes" } else { "no" },
            row.diffs,
            row.max_abs_delta,
            row.histogram,
            row.first_diff,
            row.verdict,
        )
        .map_err(|error| format!("could not format a row: {error}"))?;
        // A separator inside a field would silently shift every column after
        // it, so a row must hold exactly as many fields as the header does.
        if line.split('\t').count() != HEADER.split('\t').count() {
            return Err(format!(
                "row {} holds a separator inside one of its fields",
                row.name
            ));
        }
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

/// The headline recording: the pin, the packages the project file names, the
/// pattern digest both sides checked, and the totals per stream set.
fn summary_text(
    revision: &str,
    root: &Path,
    presets_text: &str,
    pattern_sha: &str,
    rows: &[Row],
) -> Result<String, String> {
    let corej2k = package_version(root, "CoreJ2K.Skia")?;
    let skiasharp = package_version(root, "SkiaSharp")?;
    let lossless: Vec<&Row> = rows.iter().filter(|row| row.lossless).collect();
    let mut lossy: Vec<&Row> = rows.iter().filter(|row| !row.lossless).collect();
    lossy.sort_by(|a, b| a.name.cmp(&b.name));

    let lossless_diffs: usize = lossless.iter().map(|row| row.diffs).sum();
    let lossless_samples: usize = lossless.iter().map(|row| row.samples).sum();
    let lossy_diffs: usize = lossy.iter().map(|row| row.diffs).sum();
    let lossy_samples: usize = lossy.iter().map(|row| row.samples).sum();
    let max_delta = rows.iter().map(|row| row.max_abs_delta).max().unwrap_or(0);
    // The signed totals come from the numbers `measure` carried out, not from a
    // re-read of the histogram strings: a part that stopped parsing would
    // otherwise drop samples from a total silently and `verify` would then
    // reproduce the wrong total byte for byte.
    let negative = rows.iter().map(|row| row.negative).sum::<usize>();
    let positive = rows.iter().map(|row| row.positive).sum::<usize>();
    let divergent = rows
        .iter()
        .filter(|row| row.verdict == VERDICT_DIVERGENT)
        .count();

    let mut out = String::new();
    record!(out, "format 2\n")?;
    record!(out, "revision {revision}\n")?;
    record!(
        out,
        "packages CoreJ2K.Skia {corej2k} SkiaSharp {skiasharp}\n"
    )?;
    record!(
        out,
        "packages_source {PROJECT} 11-12, the pin's physics meshing module\n"
    )?;
    record!(
        out,
        "criterion P3.10b: the decoded samples must match, and a difference blocks the row\n"
    )?;
    record!(
        out,
        "tolerance none: a separate item must land one with a committed approval artifact\n"
    )?;
    record!(
        out,
        "pattern {PATTERN_WIDTH}x{PATTERN_HEIGHT} rgb sha256 {pattern_sha}\n"
    )?;
    record!(out, "pattern_both_sides_agree true\n")?;
    record!(out, "streams {}\n", rows.len())?;
    for row in rows {
        if row.set == "preset" {
            // The oracle's own two readings of the same decode: whether the
            // bitmap conversion changed any sample, and how far the lossy
            // preset sits from the source pattern it was encoded from.
            let equals_raw = preset_field(presets_text, &row.name, "plane_equals_raw")?;
            let from_source = preset_field(presets_text, &row.name, "diff_from_source")?;
            record!(
                out,
                "preset {} {}x{} {} samples, {} differ, maximum {}, {}, plane_equals_raw {equals_raw}, diff_from_source {from_source}\n",
                row.name,
                row.width,
                row.height,
                row.samples,
                row.diffs,
                row.max_abs_delta,
                row.verdict,
            )?;
        }
    }
    record!(
        out,
        "stock_files {}\n",
        rows.iter().filter(|row| row.set == "stock").count()
    )?;
    record!(
        out,
        "stock_lossless {} files, {} samples, {} differ\n",
        rows.iter()
            .filter(|row| row.set == "stock" && row.lossless)
            .count(),
        rows.iter()
            .filter(|row| row.set == "stock" && row.lossless)
            .map(|row| row.samples)
            .sum::<usize>(),
        rows.iter()
            .filter(|row| row.set == "stock" && row.lossless)
            .map(|row| row.diffs)
            .sum::<usize>()
    )?;
    let stock: Vec<&Row> = rows.iter().filter(|row| row.set == "stock").collect();
    let stock_lossy: Vec<&Row> = stock.iter().copied().filter(|row| !row.lossless).collect();
    record!(
        out,
        "stock_lossy {} files, {} of them differ, {} of their own {} RGB samples differ, maximum {}\n",
        stock_lossy.len(),
        stock_lossy.iter().filter(|row| row.diffs > 0).count(),
        stock_lossy.iter().map(|row| row.diffs).sum::<usize>(),
        stock_lossy.iter().map(|row| row.samples).sum::<usize>(),
        stock_lossy
            .iter()
            .map(|row| row.max_abs_delta)
            .max()
            .unwrap_or(0)
    )?;
    record!(
        out,
        "stock_rgb_samples {} over all {} stock files\n",
        stock.iter().map(|row| row.samples).sum::<usize>(),
        stock.len()
    )?;
    record!(
        out,
        // The two counts are directions, not magnitudes: `negative` and
        // `positive` sum every bucket below and above CoreJ2K whatever its size,
        // so the line names no delta and the `maximum` beside them is what a
        // reader has to read for the size. An earlier cut of this line said
        // "at -1" and "at +1", which is true of the streams committed here and
        // false of any stream that differed by more, understating the divergence
        // in the one line a reader takes away — and this harness exists to
        // record divergence, so the headline is the last place it may soften one.
        // The per-magnitude counts stay in each row's `histogram` column.
        "totals over the {} presets and {} stock files, {} of {} RGB samples differ, maximum {}, {} below CoreJ2K and {} above CoreJ2K\n",
        rows.len() - stock.len(),
        stock.len(),
        lossless_diffs + lossy_diffs,
        lossless_samples + lossy_samples,
        max_delta,
        negative,
        positive
    )?;
    record!(
        out,
        "strict_parse_errors {}\n",
        rows.iter().filter(|row| row.strict != "ok").count()
    )?;
    record!(
        out,
        "decode_warnings_not_none {}\n",
        rows.iter()
            .filter(|row| row.decode_warnings != "none")
            .count()
    )?;
    record!(
        out,
        "reach_incomplete {}\n",
        rows.iter().filter(|row| !row.reach_complete).count()
    )?;
    record!(out, "divergent_streams {divergent} of {}\n", rows.len())?;
    if divergent == 0 {
        record!(out, "verdict exact\n")?;
    } else {
        // The row's own criterion: the pixels differ, so the row blocks until a
        // decoder matches. The per-stream counts, the histogram and the maximum
        // recorded above are the evidence it blocks on, and no line here grades
        // that divergence as a pass.
        record!(out, "verdict blocked\n")?;
    }
    Ok(out)
}

/// One `key value` line inside one `case <name>` block of the oracle's summary.
fn preset_field(text: &str, case: &str, key: &str) -> Result<String, String> {
    let mut inside = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            inside = rest.trim_end() == case;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(rest) = line.strip_prefix(key) {
            let rest = rest.trim_start();
            if !rest.is_empty() {
                return Ok(rest.to_owned());
            }
        }
    }
    Err(format!(
        "the oracle's summary holds no {key} line for case {case}"
    ))
}

/// The package version the project file names, so the fixture records the
/// packages the run actually used and a version bump fails `verify` until it is
/// re-recorded.
fn package_version(root: &Path, package: &str) -> Result<String, String> {
    let text = fs::read_to_string(root.join(PROJECT))
        .map_err(|error| format!("could not read {PROJECT}: {error}"))?;
    let needle = format!("Include=\"{package}\"");
    for line in text.lines() {
        if !line.contains(&needle) {
            continue;
        }
        let Some((_, rest)) = line.split_once("Version=\"") else {
            continue;
        };
        let Some((version, _)) = rest.split_once('"') else {
            continue;
        };
        return Ok(version.to_owned());
    }
    Err(format!("{PROJECT} names no {package} version"))
}

/// The first line two recordings disagree on, for a `verify` failure.
fn first_difference(committed: &str, fresh: &str) -> String {
    let committed: Vec<&str> = committed.lines().collect();
    let fresh: Vec<&str> = fresh.lines().collect();
    for index in 0..committed.len().max(fresh.len()) {
        let before = committed.get(index).copied().unwrap_or("<absent>");
        let after = fresh.get(index).copied().unwrap_or("<absent>");
        if before != after {
            return format!(
                "line {} is\n  committed: {before}\n  this run:   {after}",
                index + 1
            );
        }
    }
    "the two recordings hold the same lines".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A codestream over the ceiling is refused before its bytes are read, and
    /// the refusal names the id the hit is reported under. The limit is a
    /// parameter here so a small file trips the production check; both call
    /// sites pass [`MAX_CODESTREAM_BYTES`].
    #[test]
    fn a_codestream_over_the_ceiling_is_refused() {
        let dir = ferroan_testkit::TempDir::new("ferroan-sculpt-j2k-cap");
        let path = dir.path().join("over.j2c");
        std::fs::write(&path, b"12345").unwrap();
        let error = codestream_bytes(&path, 4).unwrap_err();
        assert!(error.contains(ferroan_diag::SCULPT_J2K_CODESTREAM_BYTES));
        assert!(error.contains("5 bytes"));
    }

    /// A stock directory that grew past the ceiling is refused whole, not
    /// decoded as a prefix of itself: a pin that adds textures has to fail the
    /// run rather than narrow the committed record without saying so.
    #[test]
    fn a_stock_directory_over_the_ceiling_is_refused() {
        let dir = ferroan_testkit::TempDir::new("ferroan-sculpt-j2k-stock");
        let stock = dir.path().join("OpenSim-Tranquillity").join(TEXTURES);
        std::fs::create_dir_all(&stock).unwrap();
        for index in 0..=MAX_STOCK_FILES {
            std::fs::write(stock.join(format!("{index:04}.j2c")), b"").unwrap();
        }
        let error = stock_dir(dir.path()).unwrap_err();
        assert!(error.contains(ferroan_diag::SCULPT_J2K_STOCK_FILES));
        assert!(error.contains(&(MAX_STOCK_FILES + 1).to_string()));
    }

    /// A declared canvas past the ceiling is refused before the parse allocates,
    /// and the refusal names the id the hit is reported under. `pnj2k::Limits` is
    /// built from the same probe that reports the geometry, so this ceiling is
    /// what bounds the decoded allocation; the boundary is the ceiling itself,
    /// which is allowed, and one sample past it, which is not.
    #[test]
    fn a_canvas_over_the_ceiling_is_refused() {
        let error = canvas(65535, 65535, "big.j2c").unwrap_err();
        assert!(error.contains(ferroan_diag::SCULPT_J2K_CANVAS_SAMPLES));
        assert!(error.contains("65535x65535"));
        assert!(canvas(4096, 4097, "over.j2c").is_err());
        // The row's largest stream, and the largest square the ceiling allows.
        assert_eq!(canvas(512, 512, "kelp.j2c").unwrap(), 262_144);
        assert_eq!(canvas(4096, 4096, "edge.j2c").unwrap(), MAX_CANVAS_SAMPLES);
    }

    /// The verdict one stream's measurement carries, at the boundary the row's
    /// criterion turns on: zero differing samples is exact and any other count is
    /// divergent, on either class. The counts are the recorded set's own — the
    /// lossless preset's 0, `ForBalanced`'s 1223, `ForHighQuality`'s 1582 and the
    /// stock set's 905 — so the criterion is tested against the measurement the
    /// fixture commits and not against a made-up one. A lossy stream that differs
    /// by one sample diverges like any other, which is the change
    /// `cargo xtask sculpt-j2k verify` cannot show, because it needs the .NET SDK
    /// and the pin and is not part of `cargo xtask check`.
    #[test]
    fn the_verdict_is_exact_only_at_zero_differing_samples() {
        assert_eq!(pixel_verdict(0), VERDICT_EXACT);
        // One differing sample diverges, however small the difference is.
        assert_eq!(pixel_verdict(1), VERDICT_DIVERGENT);
        assert_eq!(pixel_verdict(2), VERDICT_DIVERGENT);
        // The recorded set's own counts.
        assert_eq!(pixel_verdict(905), VERDICT_DIVERGENT);
        assert_eq!(pixel_verdict(1223), VERDICT_DIVERGENT);
        assert_eq!(pixel_verdict(1582), VERDICT_DIVERGENT);
    }

    /// `drop_alpha` keeps three of every four samples for a four-component plane
    /// and leaves a three-component one alone, which is what makes the two sides'
    /// planes comparable at all: the geometry checks refuse a plane that is short
    /// before it reaches this, so every input holds a whole number of pixels.
    #[test]
    fn drop_alpha_keeps_three_of_four_or_leaves_three_alone() {
        let rgba = [1u8, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(drop_alpha(&rgba, 4), vec![1, 2, 3, 5, 6, 7]);
        assert_eq!(drop_alpha(&rgba, 3), rgba.to_vec());
    }

    /// The oracle's hex plane is read bounded by the geometry the codestream
    /// declares: the right length is accepted, and a short plane, an over-long
    /// file and a non-hex digit are each refused, so none of the three can reach a
    /// comparison as a silently shorter or wrong plane.
    #[test]
    fn read_plane_refuses_everything_but_the_declared_geometry() {
        let dir = ferroan_testkit::TempDir::new("ferroan-sculpt-j2k-plane");
        let path = dir.path().join("plane.rgba.hex");
        // 2x1 RGBA: eight samples, sixteen hex characters.
        std::fs::write(&path, "00ff804011223344").unwrap();
        assert_eq!(
            read_plane(&path, 2, 1).unwrap(),
            vec![0x00, 0xff, 0x80, 0x40, 0x11, 0x22, 0x33, 0x44]
        );
        // Short by one character.
        std::fs::write(&path, "00ff80401122334").unwrap();
        assert!(
            read_plane(&path, 2, 1)
                .unwrap_err()
                .contains("15 hex characters")
        );
        // Over long: the file-size check refuses before the text is read.
        std::fs::write(&path, "00ff80401122334455").unwrap();
        assert!(read_plane(&path, 2, 1).unwrap_err().contains("over the 17"));
        // A non-hex digit, at the right length.
        std::fs::write(&path, "00ff80401122334z").unwrap();
        assert!(
            read_plane(&path, 2, 1)
                .unwrap_err()
                .contains("is not a hex digit")
        );
    }

    /// The per-sample comparison, on a hand-written plane with differences at
    /// known indices. Every number the closure rests on — the counts, the
    /// maximum, the histogram and the first difference's position, row and
    /// channel — comes out of this walk, and `verify` re-checks the recording
    /// with the same code, so a defect here would record itself and then
    /// reproduce rather than show up as a mismatch.
    #[test]
    fn the_comparison_measures_a_known_difference() {
        // 4x2 RGB: 24 samples, so a pixel is three samples, x is the pixel's
        // place in its row and y the row, and the channel is the sample's place
        // inside its pixel.
        let mut corej2k = vec![0u8; 4 * 2 * 3];
        let mut pnj2k = corej2k.clone();
        // Four differences, all in the second row and the lowest of them first,
        // so the position the walk reports is the one recorded. 13 over 3 is 4
        // while 13 over 4 is 3, so x and y here tell a pixel derived from three
        // samples per pixel apart from one derived from anything else.
        pnj2k[13] = 1;
        // pixel 4, x 0, y 1, G, one above CoreJ2K.
        corej2k[16] = 30;
        pnj2k[16] = 29;
        // pixel 5, x 1, y 1, G, one below.
        corej2k[18] = 5;
        pnj2k[18] = 4;
        // pixel 6, x 2, y 1, R, one below.
        corej2k[23] = 200;
        pnj2k[23] = 198;
        // pixel 7, x 3, y 1, B, two below — the widest difference in the set.

        let measured = measure(&pnj2k, &corej2k, 4);
        assert_eq!(measured.diffs, 4);
        assert_eq!(measured.max_abs_delta, 2);
        // Grouped by delta and ordered by it: -2 once, -1 twice, +1 once.
        assert_eq!(measured.histogram, "-2x1 -1x2 +1x1");
        // The same counts as numbers, which is what the headline totals are built
        // from: three below and one above, partitioning the four differences.
        assert_eq!(measured.negative, 3);
        assert_eq!(measured.positive, 1);
        assert_eq!(measured.negative + measured.positive, measured.diffs);
        assert_eq!(
            measured.first_diff,
            "sample 13 (x 0, y 1, G): CoreJ2K 0 pnj2k 1 delta +1"
        );

        // A difference in the first row reports y 0 and the channel of its place
        // inside the pixel, which the second row cannot show.
        corej2k[2] = 7;
        pnj2k[2] = 8;
        let row_zero = measure(&pnj2k, &corej2k, 4);
        assert_eq!(row_zero.diffs, 5);
        assert_eq!(row_zero.max_abs_delta, 2);
        assert_eq!(
            row_zero.first_diff,
            "sample 2 (x 0, y 0, B): CoreJ2K 7 pnj2k 8 delta +1"
        );

        // Two identical planes measure nothing, and the dashes above are what a
        // stream that matches on every sample records.
        let same = measure(&corej2k, &corej2k, 4);
        assert_eq!(same.diffs, 0);
        assert_eq!(same.max_abs_delta, 0);
        assert_eq!(same.histogram, "-");
        assert_eq!(same.first_diff, "-");
        assert_eq!(same.negative, 0);
        assert_eq!(same.positive, 0);
    }

    /// The signed counts the headline totals are built from, over the histogram
    /// shapes the committed fixture records. The totals used to be re-read out of
    /// the histogram string, so a part that stopped parsing was skipped and the
    /// total came out low with nothing left to show it — and `verify`, re-running
    /// the same walk, would have reproduced the low total byte for byte. These
    /// are the recorded shapes measured as numbers, and the two sides must
    /// partition the differences.
    #[test]
    fn the_signed_counts_partition_the_differences() {
        // The recorded set's own shape, `ForBalanced`'s "-1x632 +1x591".
        let corej2k = vec![100u8; 12_288];
        let mut pnj2k = corej2k.clone();
        for value in pnj2k.iter_mut().take(632) {
            *value = 99;
        }
        for value in pnj2k.iter_mut().skip(632).take(1_223 - 632) {
            *value = 101;
        }
        let balanced = measure(&pnj2k, &corej2k, 64);
        assert_eq!(balanced.histogram, "-1x632 +1x591");
        assert_eq!(balanced.diffs, 1_223);
        assert_eq!(balanced.max_abs_delta, 1);
        assert_eq!(balanced.negative, 632);
        assert_eq!(balanced.positive, 591);
        assert_eq!(balanced.negative + balanced.positive, balanced.diffs);

        // One side only, where a re-parse keyed on a sign could drop the other.
        let mut below = vec![100u8; 24];
        let source = below.clone();
        below[7] = 98;
        let one_side = measure(&below, &source, 4);
        assert_eq!(one_side.histogram, "-2x1");
        assert_eq!(one_side.negative, 1);
        assert_eq!(one_side.positive, 0);
        assert_eq!(one_side.negative + one_side.positive, one_side.diffs);

        // The shape a stream that matches on every sample records.
        let same = measure(&corej2k, &corej2k, 64);
        assert_eq!(same.histogram, "-");
        assert_eq!(same.negative, 0);
        assert_eq!(same.positive, 0);
        assert_eq!(same.negative + same.positive, same.diffs);
    }

    /// One synthetic stock row, carrying the counts the summary's totals sum.
    fn summary_row(name: &str, diffs: usize, negative: usize, positive: usize) -> Row {
        Row {
            set: "stock",
            name: name.to_owned(),
            bytes: 16,
            sha256: String::new(),
            lossless: false,
            width: 2,
            height: 2,
            components: 3,
            samples: 100,
            strict: "ok".to_owned(),
            parse_warnings: "none".to_owned(),
            decode_warnings: "none".to_owned(),
            reach_complete: true,
            cs_plane_sha256: String::new(),
            pj_plane_sha256: String::new(),
            all_match: diffs == 0,
            diffs,
            max_abs_delta: i64::from(diffs != 0),
            negative,
            positive,
            histogram: if diffs == 0 {
                "-".to_owned()
            } else {
                format!("-{negative}x{negative} +{positive}x{positive}")
            },
            first_diff: "-".to_owned(),
            verdict: pixel_verdict(diffs).to_owned(),
        }
    }

    /// The headline recording's own lines, on synthetic rows: the signed totals
    /// are the sums of the numbers `measure` carried out and not of a re-read of
    /// the histogram strings, and the verdict says `blocked` while any stream
    /// diverges and `exact` only when none does. The fixture witnesses both at
    /// the real measurement, but `verify` needs the .NET SDK and the pin and is
    /// not part of `cargo xtask check`, so without this a flipped verdict, or a
    /// total summed from a field that is not the counts, would leave every gate
    /// green and the recording would say `verdict pass` to a row that blocks.
    #[test]
    fn the_summary_totals_and_verdict_come_from_the_rows() {
        let dir = ferroan_testkit::TempDir::new("ferroan-sculpt-j2k-summary");
        let project = dir.path().join(PROJECT);
        std::fs::create_dir_all(project.parent().unwrap())
            .expect("the test's own temporary directory");
        std::fs::write(
            &project,
            "<Project Include=\"CoreJ2K.Skia\" Version=\"2.4.2.112\" />\n\
             <Project Include=\"SkiaSharp\" Version=\"4.157.0\" />\n",
        )
        .expect("the test's own temporary directory");

        // One stream that matches and one that diverges on three samples, two
        // below CoreJ2K and one above.
        let mut diverges = summary_row("diverges", 3, 2, 1);
        // This histogram is deliberately inconsistent with the counts, and that
        // is the whole point of it. `measure` renders the string from the same map
        // the counts come from, so in production the two agree and a row whose
        // string disagrees can only be built here. If `summary_text` ever went
        // back to re-deriving the headline totals by re-parsing the string, it
        // would read 7 below and 4 above instead of the 2 and 1 this row carries —
        // and a re-parse that counted parts rather than the counts inside them
        // would read 1 and 1 — so either regression reddens the assertion below.
        // As it stands the totals can only come from the numbers, which is the
        // property this round changed.
        diverges.histogram = "-1x7 +1x4".to_owned();
        let rows = vec![summary_row("matches", 0, 0, 0), diverges];
        let summary = summary_text("test-revision", dir.path(), "", "PATTERN", &rows)
            .expect("the summary builds from synthetic rows");
        assert!(
            summary.contains(
                "totals over the 0 presets and 2 stock files, 3 of 200 RGB samples differ, \
                 maximum 1, 2 below CoreJ2K and 1 above CoreJ2K\n"
            ),
            "the totals are not the sums of the rows' counts:\n{summary}"
        );
        assert!(summary.contains("divergent_streams 1 of 2\n"), "{summary}");
        assert!(summary.contains("verdict blocked\n"), "{summary}");
        assert!(
            !summary.contains("verdict pass"),
            "the recording still grades a pass:\n{summary}"
        );

        // Two matching streams are the only thing that earns `exact`.
        let exact = vec![summary_row("one", 0, 0, 0), summary_row("two", 0, 0, 0)];
        let summary = summary_text("test-revision", dir.path(), "", "PATTERN", &exact)
            .expect("the summary builds from synthetic rows");
        assert!(
            summary.contains(
                "totals over the 0 presets and 2 stock files, 0 of 200 RGB samples differ, \
                 maximum 0, 0 below CoreJ2K and 0 above CoreJ2K\n"
            ),
            "{summary}"
        );
        assert!(summary.contains("divergent_streams 0 of 2\n"), "{summary}");
        assert!(summary.contains("verdict exact\n"), "{summary}");
    }
}
