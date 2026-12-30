use anyhow::Result;
use std::io::{self, Write};

pub fn cmd_uninstall() -> Result<()> {
    let current_exe = std::env::current_exe().ok();

    println!("🗑  正在卸载 openatrading...\n");

    // 停止并卸载 gateway 服务（与 `openatrading gateway uninstall` 同一实现）
    if let Err(error) = crate::cli::service_cmd::cmd_gateway_uninstall() {
        println!("  ⚠ 服务卸载跳过: {error}");
    }

    // 询问是否删除配置
    print!("  是否删除用户配置 ~/.atrading ？ [y/N] ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    if input.trim().eq_ignore_ascii_case("y") {
        let home = openatrading_core::atrading_home();
        if home.exists() {
            std::fs::remove_dir_all(&home)?;
            println!("  ✓ 已删除 {}", home.display());
        }
    }

    // 删除自身
    if let Some(exe) = current_exe {
        if exe.exists() {
            let _ = std::fs::remove_file(&exe);
            println!("  ✓ 已移除 {}", exe.display());
        }
    }

    println!("\n✅ openatrading 已卸载");
    Ok(())
}
