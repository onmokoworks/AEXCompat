#[cfg(windows)]
fn main() {
    use aexcompat_broker::selftest::{Workers, run};
    use std::path::{Component, PathBuf};
    aexcompat_broker::observability::init();
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: broker <selftest|render-video-batch> <json arguments>");
        std::process::exit(2);
    }
    let executable = std::env::current_exe().expect("current executable");
    let directory = executable.parent().expect("executable directory");
    let repository = directory
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("repository root");
    if args.len() == 4 && args[1] == "render-video-batch" {
        // The batch takes its default deadline from AEXCOMPAT_FRAME_DEADLINE_MS
        // (issue #1769); a malformed value is a configuration error, reported
        // here because the batch failure below is deliberately opaque.
        if let Err(error) = aexcompat_broker::image_render::interactive_frame_deadline_ms() {
            eprintln!("{error}");
            std::process::exit(2);
        }
        let passed = match aexcompat_broker::render_session::run_video_batch(
            repository,
            &PathBuf::from(&args[2]),
            &PathBuf::from(&args[3]),
            // The CLI inherits the broker's environment and reads the opt-in
            // minidump directory from AEXCOMPAT_MINIDUMP_DIR as before.
            &Default::default(),
        ) {
            Ok(passed) => passed,
            Err(_) => {
                eprintln!("batch video render session failed");
                std::process::exit(2);
            }
        };
        std::process::exit(if passed { 0 } else { 3 });
    }
    if args.len() != 3 || !args[2].ends_with(".json") {
        eprintln!("usage: broker <selftest> <create-new-json-output>");
        std::process::exit(2);
    }
    if args[1] != "selftest" {
        eprintln!("unknown broker operation");
        std::process::exit(2);
    }
    let output_root = repository.join("target").join("broker-selftest");
    std::fs::create_dir_all(&output_root).expect("create broker selftest root");
    let requested = PathBuf::from(&args[2]);
    if requested
        .components()
        .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        eprintln!("output traversal is forbidden");
        std::process::exit(2);
    }
    let output = if requested.is_absolute() {
        requested
    } else {
        repository.join(requested)
    };
    let parent = output.parent().expect("output parent");
    std::fs::create_dir_all(parent).expect("create output parent");
    if !parent
        .canonicalize()
        .expect("canonical output parent")
        .starts_with(output_root.canonicalize().expect("canonical output root"))
    {
        eprintln!("output must stay under broker selftest root");
        std::process::exit(2);
    }
    let workers = Workers {
        exit0: directory.join("dummy_exit0.exe"),
        sleep: directory.join("dummy_sleep.exe"),
        abort: directory.join("dummy_abort.exe"),
    };
    let passed = run(&workers, &output).expect("broker selftest");
    std::process::exit(if passed { 0 } else { 1 });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("broker selftest requires Windows");
    std::process::exit(2);
}
