use std::path::PathBuf;

fn main() {
    let proto_dir = PathBuf::from("proto");
    let protos = [
        proto_dir.join("ukey.proto"),
        proto_dir.join("securemessage.proto"),
        proto_dir.join("securegcm.proto"),
        proto_dir.join("device_to_device_messages.proto"),
        proto_dir.join("offline_wire_formats.proto"),
        proto_dir.join("sharing_enums.proto"),
        proto_dir.join("wire_format.proto"),
    ];

    for p in &protos {
        println!("cargo:rerun-if-changed={}", p.display());
    }

    if std::env::var_os("PROTOC").is_none() {
        #[cfg(unix)]
        for candidate in ["/opt/homebrew/bin/protoc", "/usr/local/bin/protoc"] {
            if std::path::Path::new(candidate).exists() {
                std::env::set_var("PROTOC", candidate);
                break;
            }
        }
    }

    if std::env::var_os("PROTOC").is_none() && !protoc_in_path() {
        let vendored =
            protoc_bin_vendored::protoc_bin_path().expect("vendored protoc unavailable");
        std::env::set_var("PROTOC", vendored);
    }

    prost_build::Config::new()
        .compile_protos(&protos, &[proto_dir])
        .expect("failed to compile Quick Share protobuf schemas");
}

fn protoc_in_path() -> bool {
    let bin = if cfg!(windows) { "protoc.exe" } else { "protoc" };
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
        .unwrap_or(false)
}
