export type Platform = "macos" | "windows" | "linux";

export function detectPlatform(): Platform {
  if (typeof navigator === "undefined") return "macos";
  const ua = navigator.userAgent || "";
  const plat = navigator.platform || "";
  if (/Win/i.test(plat) || /Windows/i.test(ua)) return "windows";
  if (/Mac/i.test(plat) || /Macintosh|Mac OS X/i.test(ua)) return "macos";
  return "linux";
}

export function normalizePlatform(raw?: string | null): Platform {
  const lower = (raw ?? "").toLowerCase();
  if (lower === "windows" || lower === "win32") return "windows";
  if (lower === "macos" || lower === "darwin") return "macos";
  if (lower === "linux") return "linux";
  return detectPlatform();
}

export function isMac(p: Platform): boolean {
  return p === "macos";
}

export function isWindows(p: Platform): boolean {
  return p === "windows";
}

export function fileManagerName(p: Platform): string {
  switch (p) {
    case "windows":
      return "Explorer";
    case "linux":
      return "Files";
    default:
      return "Finder";
  }
}

export function revealInFileManagerLabel(p: Platform): string {
  return `Show in ${fileManagerName(p)}`;
}

export function deviceNoun(p: Platform): string {
  switch (p) {
    case "windows":
      return "PC";
    case "linux":
      return "computer";
    default:
      return "Mac";
  }
}

export function osDisplayName(p: Platform): string {
  switch (p) {
    case "windows":
      return "Windows";
    case "linux":
      return "Linux";
    default:
      return "macOS";
  }
}

export function clipboardShortcutLabel(p: Platform): string {
  if (p === "macos") return "⌥⌘C";
  // Ctrl+Alt is AltGr on many Windows keyboards, so the app uses Win+Alt there.
  return p === "windows" ? "Win+Alt+C" : "Ctrl+Alt+C";
}

export function adbInstallCommand(p: Platform): string {
  switch (p) {
    case "windows":
      return "winget install Google.PlatformTools";
    case "linux":
      return "sudo apt install adb";
    default:
      return "brew install android-platform-tools";
  }
}

export function applyPlatformDataset(p: Platform): void {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.platform = p;
  }
}
