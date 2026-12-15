import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  accessSync,
  chmodSync,
  constants,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));
const DIST_INDEX = join(ROOT, "dist", "index.html");
const TAURI_DIR = join(ROOT, "src-tauri");
const TAURI_BIN = join(TAURI_DIR, "target", "release", "weslack-desktop");
const OTHER_ARCH_TRIPLE = process.arch === "arm64" ? "x86_64-apple-darwin" : "aarch64-apple-darwin";
const OTHER_ARCH_BIN = join(TAURI_DIR, "target", OTHER_ARCH_TRIPLE, "release", "weslack-desktop");
const VERSION = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8")).version;
const ICON_SRC = join(TAURI_DIR, "icons", "icon.png");
const BUNDLE_DIR = join(TAURI_DIR, "target", "release", "bundle", "macos");
const APP_BUNDLE = join(BUNDLE_DIR, "WeSlack.app");

const shouldInstall = process.argv.includes("--install");
const skipBuild = process.argv.includes("--skip-build");
const buildUniversal = process.argv.includes("--universal");
const buildDmg = process.argv.includes("--dmg");

if (!existsSync(DIST_INDEX)) {
  console.error("[bundle-macos-app] dist/index.html missing; run `npm run build` first.");
  process.exit(1);
}

if (!skipBuild) {
  execFileSync(
    "cargo",
    [
      "build",
      "--release",
      "--manifest-path",
      join(TAURI_DIR, "Cargo.toml"),
      "--features",
      "tauri/custom-protocol",
      "--offline",
    ],
    { cwd: ROOT, stdio: "inherit" },
  );
  if (buildUniversal) {
    execFileSync(
      "cargo",
      [
        "build",
        "--release",
        "--target",
        OTHER_ARCH_TRIPLE,
        "--manifest-path",
        join(TAURI_DIR, "Cargo.toml"),
        "--features",
        "tauri/custom-protocol",
        "--offline",
      ],
      { cwd: ROOT, stdio: "inherit" },
    );
  }
}

if (!existsSync(TAURI_BIN)) {
  console.error(`[bundle-macos-app] Release binary not found at ${TAURI_BIN}`);
  process.exit(1);
}

rmSync(APP_BUNDLE, { recursive: true, force: true });
const macosDir = join(APP_BUNDLE, "Contents", "MacOS");
const resourcesDir = join(APP_BUNDLE, "Contents", "Resources");
mkdirSync(macosDir, { recursive: true });
mkdirSync(resourcesDir, { recursive: true });

const destBin = join(macosDir, "weslack-desktop");
let appBinary = TAURI_BIN;
let isUniversal = false;
if (existsSync(OTHER_ARCH_BIN)) {
  const freshCrossArch =
    buildUniversal ||
    Math.abs(statSync(OTHER_ARCH_BIN).mtimeMs - statSync(TAURI_BIN).mtimeMs) < 300_000;
  if (freshCrossArch) {
    const universalBin = join(TAURI_DIR, "target", "release", "weslack-desktop-universal");
    execFileSync("/usr/bin/lipo", ["-create", TAURI_BIN, OTHER_ARCH_BIN, "-output", universalBin], {
      stdio: "inherit",
    });
    appBinary = universalBin;
    isUniversal = true;
  }
} else if (buildUniversal) {
  console.error(`[bundle-macos-app] Universal requested but missing cross-arch binary: ${OTHER_ARCH_BIN}`);
  process.exit(1);
}
copyFileSync(appBinary, destBin);
chmodSync(destBin, 0o755);

// Generate multi-resolution macOS AppIcon.icns via sips + iconutil
if (existsSync(ICON_SRC)) {
  const tmpBase = mkdtempSync(join(tmpdir(), "weslack-iconset-"));
  const iconsetDir = join(tmpBase, "AppIcon.iconset");
  mkdirSync(iconsetDir, { recursive: true });
  const sizes = [
    ["icon_16x16.png", 16],
    ["icon_16x16@2x.png", 32],
    ["icon_32x32.png", 32],
    ["icon_32x32@2x.png", 64],
    ["icon_128x128.png", 128],
    ["icon_128x128@2x.png", 256],
    ["icon_256x256.png", 256],
    ["icon_256x256@2x.png", 512],
    ["icon_512x512.png", 512],
    ["icon_512x512@2x.png", 1024],
  ];
  try {
    for (const [name, px] of sizes) {
      execFileSync(
        "/usr/bin/sips",
        ["-s", "format", "png", "-z", String(px), String(px), ICON_SRC, "--out", join(iconsetDir, name)],
        { stdio: "ignore" },
      );
    }
    try {
      execFileSync("/usr/bin/iconutil", ["-c", "icns", iconsetDir, "-o", join(resourcesDir, "AppIcon.icns")], {
        stdio: "ignore",
      });
    } catch {
      execFileSync("/usr/bin/sips", ["-s", "format", "icns", ICON_SRC, "--out", join(resourcesDir, "AppIcon.icns")], {
        stdio: "ignore",
      });
    }
  } finally {
    rmSync(tmpBase, { recursive: true, force: true });
  }
}

const infoPlist = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleDisplayName</key>
  <string>WeSlack</string>
  <key>CFBundleExecutable</key>
  <string>weslack-desktop</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>io.weslack.sidecar</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>WeSlack</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>WeSlack 仅在本机离线转写您显式授权会话中的微信语音消息，音频绝不上传服务器。</string>
</dict>
</plist>
`;
writeFileSync(join(APP_BUNDLE, "Contents", "Info.plist"), infoPlist, "utf8");

function resolveCodesignIdentity() {
  const explicit = (process.env.WESLACK_CODESIGN_IDENTITY || "").trim();
  if (explicit) return explicit;
  const preferred = "WeSlack Local Signer";
  const localKeychain = join(homedir(), "Library", "Keychains", "weslack-codesign.keychain-db");
  if (existsSync(localKeychain)) {
    try {
      execFileSync("/usr/bin/security", ["unlock-keychain", "-p", "", localKeychain], {
        stdio: "ignore",
      });
    } catch {
      // 钥匙串若被手动改过密码，留给 codesign 返回清晰报错
    }
  }
  try {
    const out = execFileSync("/usr/bin/security", ["find-identity", "-p", "codesigning"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
    if (out.includes(`"${preferred}"`)) {
      return preferred;
    }
  } catch {
    // 找不到本机签名证书时回落 ad-hoc，确保离线构建不阻塞
  }
  return "-";
}

const SIGN_IDENTITY = resolveCodesignIdentity();

execFileSync("/usr/bin/codesign", ["--force", "--deep", "--sign", SIGN_IDENTITY, APP_BUNDLE], {
  stdio: "inherit",
});

let installedPath = null;
if (shouldInstall) {
  let targetDir = "/Applications";
  try {
    accessSync(targetDir, constants.W_OK);
  } catch {
    targetDir = join(homedir(), "Applications");
    mkdirSync(targetDir, { recursive: true });
  }
  installedPath = join(targetDir, "WeSlack.app");
  rmSync(installedPath, { recursive: true, force: true });
  cpSync(APP_BUNDLE, installedPath, { recursive: true });
  execFileSync("/usr/bin/codesign", ["--force", "--deep", "--sign", SIGN_IDENTITY, installedPath], {
    stdio: "inherit",
  });
  const lsregister =
    "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
  if (existsSync(lsregister)) {
    execFileSync(lsregister, ["-f", installedPath], { stdio: "ignore" });
  }
}

let dmgPath = null;
let dmgSha256 = null;
const archTag = isUniversal ? "universal" : process.arch;
if (buildDmg) {
  dmgPath = join(BUNDLE_DIR, `WeSlack-${VERSION}-macos-${archTag}.dmg`);
  rmSync(dmgPath, { force: true });
  const stageDir = mkdtempSync(join(tmpdir(), "weslack-dmg-stage-"));
  try {
    cpSync(APP_BUNDLE, join(stageDir, "WeSlack.app"), { recursive: true });
    symlinkSync("/Applications", join(stageDir, "Applications"));
    execFileSync(
      "/usr/bin/hdiutil",
      [
        "create",
        "-volname",
        `WeSlack ${VERSION}`,
        "-srcfolder",
        stageDir,
        "-ov",
        "-format",
        "UDZO",
        dmgPath,
      ],
      { stdio: "inherit" },
    );
  } finally {
    rmSync(stageDir, { recursive: true, force: true });
  }
  execFileSync("/usr/bin/codesign", ["--force", "--sign", SIGN_IDENTITY, dmgPath], {
    stdio: "inherit",
  });
  execFileSync("/usr/bin/hdiutil", ["verify", dmgPath], { stdio: "inherit" });
  dmgSha256 = createHash("sha256").update(readFileSync(dmgPath)).digest("hex");
}

console.log(
  JSON.stringify(
    {
      ok: true,
      version: VERSION,
      arch: archTag,
      bundlePath: APP_BUNDLE,
      dmgPath,
      dmgSha256,
      installedPath,
      signingIdentity: SIGN_IDENTITY,
    },
    null,
    2,
  ),
);
