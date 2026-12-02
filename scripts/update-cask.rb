#!/usr/bin/env ruby
# frozen_string_literal: true

# 更新 Homebrew cask 的 version / 下载 URL / sha256 / livecheck。
#
# 只发布 Apple Silicon（arm64）：Intel Mac 的 DMG 自 v0.29 起下线，cask 用
# `depends_on arch: :arm64` 声明，Intel 机器上 brew 会直接提示不兼容。
#
# 环境变量：
#   BREW_CASK          cask 文件路径（必填）
#   BREW_VERSION       版本号，不含前导 v（必填）
#   BREW_SHA_AARCH64   Apple Silicon DMG 的 sha256；留空写 :no_check
#   BREW_BASE_URL      Release 下载地址前缀，默认 GitHub Releases

cask    = ENV.fetch("BREW_CASK")
version = ENV.fetch("BREW_VERSION")
sha_arm = ENV.fetch("BREW_SHA_AARCH64", "")
base    = ENV.fetch("BREW_BASE_URL", "https://github.com/oouxx/homebrew-openatrading/releases/download")

src = File.read(cask, encoding: "UTF-8")

# version
src.sub!(/^  version "[^"]*"/, %(  version "#{version}"))

# 兼容旧格式：移除顶层 sha256 :no_check
src.sub!(/^  sha256 :no_check\n/, "")

sha_value = sha_arm.empty? ? ":no_check" : %("#{sha_arm}")
# \#{version} 保持为 cask 内的变量插值
url = %(#{base}/v\#{version}/openatrading_\#{version}_aarch64.dmg)
stanza = "  depends_on arch: :arm64\n" \
         "  url \"#{url}\"\n" \
         "  sha256 #{sha_value}\n"

# 旧的双架构分支 → 单架构整段替换；已经是单架构时原地刷新。
unless src.sub!(/  if Hardware::CPU\.intel\?\n.*?  end\n/m, stanza)
  src.sub!(/^  depends_on arch: .*$/, "  depends_on arch: :arm64")
  src.sub!(/^  url .*$/, "  url \"#{url}\"")
  src.sub!(/^  sha256 .*$/, "  sha256 #{sha_value}")
  unless src.include?("depends_on arch:")
    src.sub!(/^  url /, "  depends_on arch: :arm64\n  url ")
  end
end

# livecheck：GitHub Releases 策略
src.sub!(/  livecheck do\n.*?  end\n/m,
         "  livecheck do\n    url :url\n    strategy :github_latest\n  end\n")

File.write(cask, src)
puts "✅ 已更新 #{cask} → #{version}"
