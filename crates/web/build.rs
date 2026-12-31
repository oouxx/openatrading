fn main() {
    // ── Git commit short hash ──────────────────────────────────────────
    // Get the short hash of the commit that the current tag points to.
    // Falls back to HEAD short hash if not on a tag.
    // 优先读 GIT_COMMIT_SHORT：Docker/CI 的构建上下文里没有 .git（也不该 COPY 进去，
    // 否则每次 commit 都会击穿层缓存），只靠 `git rev-parse` 会永远得到 "unknown"。
    let commit_short = std::env::var("GIT_COMMIT_SHORT")
        .ok()
        .map(|v| v.trim().chars().take(7).collect::<String>())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "--short", "HEAD"])
                .output()
                .ok()
                .and_then(|o| {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s)
                    }
                })
        })
        .unwrap_or_else(|| "unknown".to_string());

    println!("cargo:rustc-env=GIT_COMMIT_SHORT={commit_short}");
    println!("cargo:rerun-if-env-changed=GIT_COMMIT_SHORT");

    // 当前 commit 变化时重跑本脚本：Docker 没 .git，靠 GIT_COMMIT_SHORT 注入；
    // 本地/CI 有 .git 时监听 HEAD、分支/标签 ref 与 packed-refs，避免
    // 增量构建一直沿用上一次构建的旧 hash。
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let watch = |path: &std::path::Path| {
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    };
    watch(&root.join("Cargo.lock"));
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(args)
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|value| !value.is_empty())
    };
    if let Some(git_dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        let git_dir = std::path::PathBuf::from(git_dir);
        watch(&git_dir.join("HEAD"));
    }
    if let Some(common_dir) = git(&["rev-parse", "--git-common-dir"]) {
        let common_dir = std::path::PathBuf::from(common_dir);
        let common_dir = if common_dir.is_absolute() {
            common_dir
        } else {
            root.join(common_dir)
        };
        watch(&common_dir.join("refs"));
        watch(&common_dir.join("packed-refs"));
    }

    // ── pi-rs engine version ───────────────────────────────────────────
    // Parse from Cargo.lock at workspace root: look for pi-coding-agent's
    // git source tag (e.g. "tag=v1.80.3").
    let pi_rs_version = std::env::current_dir()
        .ok()
        .and_then(|cwd| {
            // Walk up to find Cargo.lock (workspace root)
            let mut dir = cwd;
            loop {
                let lock = dir.join("Cargo.lock");
                if lock.exists() {
                    return Some(lock);
                }
                if !dir.pop() {
                    return None;
                }
            }
        })
        .and_then(|lock_path| {
            let content = std::fs::read_to_string(&lock_path).ok()?;
            // Find pi-coding-agent entry and extract tag from source
            let lines: Vec<&str> = content.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                if line.trim() == "name = \"pi-coding-agent\"" {
                    // Look for source line in subsequent lines
                    for l in lines[i..].iter().take(10) {
                        let l = l.trim();
                        if l.starts_with("source = \"git+") {
                            if let Some(tag_start) = l.find("tag=") {
                                let tag_val = &l[tag_start + 4..];
                                if let Some(end) = tag_val.find(['#', '"']) {
                                    let ver = &tag_val[..end];
                                    return Some(ver.to_string());
                                }
                            }
                        }
                    }
                }
            }
            None
        })
        .unwrap_or_else(|| "unknown".to_string());

    println!("cargo:rustc-env=PI_RS_VERSION={pi_rs_version}");
    println!("cargo:rerun-if-env-changed=PI_RS_VERSION");
}
