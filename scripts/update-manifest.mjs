// Writes latest.json, which installed apps read to find updates.
//
// Usage: node scripts/update-manifest.mjs <version> <out.json> <base-url> <platform[,platform]=file>...
//
// Every file must have its `.sig` next to it. Signatures are verified against the public key in
// tauri.conf.json first: a release signed with the wrong key can never be installed.
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [version, out, baseUrl, ...entries] = process.argv.slice(2);
if (!version || !out || !baseUrl || entries.length === 0) {
  console.error("Usage: update-manifest.mjs <version> <out.json> <base-url> <platform=file>...");
  process.exit(1);
}

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const conf = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8"));
const decodeLines = (base64) => Buffer.from(base64, "base64").toString("utf8").split("\n");

// minisign: 2 bytes algorithm, 8 bytes key id, then the key or signature.
const pub = Buffer.from(decodeLines(conf.plugins.updater.pubkey)[1], "base64");
const publicKey = createPublicKey({
  key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), pub.subarray(10)]),
  format: "der",
  type: "spki",
});

function checkedSignature(file) {
  const encoded = readFileSync(`${file}.sig`, "utf8").trim();
  const [, sigLine, commentLine, globalLine] = decodeLines(encoded);
  const sig = Buffer.from(sigLine, "base64");
  const comment = commentLine.replace(/^trusted comment: /, "");
  if (!sig.subarray(2, 10).equals(pub.subarray(2, 10))) {
    throw new Error(`${file} was signed with a different key than the one in tauri.conf.json`);
  }
  const digest = createHash("blake2b512").update(readFileSync(file)).digest();
  const signed = Buffer.concat([sig.subarray(10), Buffer.from(comment)]);
  if (
    sig.subarray(0, 2).toString() !== "ED" ||
    !verify(null, digest, publicKey, sig.subarray(10)) ||
    !verify(null, signed, publicKey, Buffer.from(globalLine, "base64"))
  ) {
    throw new Error(`The signature of ${file} is not valid`);
  }
  if (!comment.split("\t").includes(`version:${version}`)) {
    throw new Error(`${file} is not signed for version ${version} (${comment})`);
  }
  return encoded;
}

const platforms = {};
for (const entry of entries) {
  const at = entry.indexOf("=");
  const file = entry.slice(at + 1);
  const signature = checkedSignature(file);
  const url = `${baseUrl}/${encodeURIComponent(basename(file))}`;
  for (const platform of entry.slice(0, at).split(",")) platforms[platform] = { signature, url };
}

writeFileSync(
  out,
  `${JSON.stringify({ version, pub_date: new Date().toISOString(), platforms }, null, 2)}\n`
);
console.log(`Wrote ${out} for ${Object.keys(platforms).join(", ")}`);
