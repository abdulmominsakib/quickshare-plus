import { useEffect, useRef, useState } from "react";
import QRCode from "qrcode";
import { Check, Copy, QrCode, X } from "lucide-react";
import { writeClipboardText } from "../lib/tauri";

interface QrModalProps {
  mode: "send" | "receive";
  qrUrl?: string;
  onPairUrl?: (url: string) => Promise<void>;
  onClose: () => void;
}

export function QrModal({ mode, qrUrl, onPairUrl, onClose }: QrModalProps) {
  const [svgMarkup, setSvgMarkup] = useState<string>("");
  const [pasteInput, setPasteInput] = useState("");
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const copiedTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
    };
  }, []);

  useEffect(() => {
    setError(null);
  }, [mode]);

  useEffect(() => {
    if (mode === "send" && qrUrl) {
      QRCode.toString(qrUrl, {
        type: "svg",
        margin: 1,
        width: 210,
        color: {
          dark: "#111318",
          light: "#ffffff",
        },
      })
        .then(setSvgMarkup)
        .catch(() => setSvgMarkup(""));
    }
  }, [mode, qrUrl]);

  const handleCopy = async () => {
    if (!qrUrl) return;
    setError(null);
    try {
      await writeClipboardText(qrUrl);
      setCopied(true);
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = setTimeout(() => setCopied(false), 1800);
    } catch (err) {
      setError(String(err));
    }
  };

  const handleSubmitReceive = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!onPairUrl || !pasteInput.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await onPairUrl(pasteInput.trim());
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/30 backdrop-blur-xs p-4">
      <div className="glass-elevated w-full max-w-[400px] rounded-2xl p-6 relative">
        <button
          onClick={onClose}
          className="absolute top-4 right-4 w-7 h-7 rounded-full bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] flex items-center justify-center text-[var(--text-secondary)] cursor-pointer"
          aria-label="Close"
        >
          <X className="w-4 h-4" />
        </button>

        <div className="flex items-center gap-2.5 mb-2">
          <div className="w-8 h-8 rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center">
            <QrCode className="w-4 h-4" />
          </div>
          <h3 className="text-[16px] font-semibold text-[var(--text-primary)]">
            {mode === "send" ? "Scan to Pair Receiver" : "Pair with Sender QR"}
          </h3>
        </div>

        {mode === "send" ? (
          <div className="space-y-4 mt-3">
            <p className="text-[12.5px] text-[var(--text-secondary)] leading-relaxed">
              Scan this Quick Share code with your Android camera or another QuickShare+ device to connect directly over Wi-Fi without Bluetooth beacons.
            </p>
            <div className="flex justify-center">
              <div className="bg-white p-3.5 rounded-2xl border border-[var(--border-hairline)] shadow-xs">
                {svgMarkup ? (
                  <div dangerouslySetInnerHTML={{ __html: svgMarkup }} />
                ) : (
                  <div className="w-[210px] h-[210px] flex items-center justify-center text-xs text-neutral-400">
                    Generating QR...
                  </div>
                )}
              </div>
            </div>
            {error && (
              <div className="text-[12px] text-[var(--red)] bg-[var(--red)]/10 px-3 py-2 rounded-lg">
                {error}
              </div>
            )}
            {qrUrl && (
              <button
                onClick={handleCopy}
                className={`w-full py-2 px-3 rounded-xl text-[12.5px] font-medium flex items-center justify-center gap-2 cursor-pointer transition-colors ${
                  copied
                    ? "bg-[var(--green)]/15 text-[var(--green)]"
                    : "bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)]"
                }`}
              >
                {copied ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                {copied ? "Copied Pairing URL" : "Copy Pairing URL"}
              </button>
            )}
          </div>
        ) : (
          <form onSubmit={handleSubmitReceive} className="space-y-4 mt-3">
            <p className="text-[12.5px] text-[var(--text-secondary)] leading-relaxed">
              Paste a <code className="text-[11.5px] px-1 py-0.5 rounded bg-[var(--bg-subtle)]">https://quickshare.google/qrcode#key=...</code> URL from a sending Android or QuickShare+ device.
            </p>
            <input
              type="text"
              value={pasteInput}
              onChange={(e) => setPasteInput(e.target.value)}
              placeholder="https://quickshare.google/qrcode#key=..."
              className="w-full px-3.5 py-2.5 rounded-xl bg-[var(--bg-subtle)] border border-[var(--border-hairline)] focus:outline-none focus:border-[var(--accent)] text-[13px] text-[var(--text-primary)]"
              autoFocus
            />
            {error && (
              <div className="text-[12px] text-[var(--red)] bg-[var(--red)]/10 px-3 py-2 rounded-lg">
                {error}
              </div>
            )}
            <div className="flex gap-2 justify-end">
              <button
                type="button"
                onClick={onClose}
                className="px-4 py-2 rounded-xl text-[13px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={busy || !pasteInput.trim()}
                className="px-4 py-2 rounded-xl text-[13px] font-medium bg-[var(--accent)] hover:bg-[var(--accent-hover)] disabled:opacity-50 text-white cursor-pointer"
              >
                {busy ? "Pairing..." : "Pair Receiver"}
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}
