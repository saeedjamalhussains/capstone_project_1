fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The one contract shared with the Go gateway.
    println!("cargo:rerun-if-changed=../proto/tsbt/v1/core.proto");
    tonic_prost_build::configure()
        .build_client(true)
        .compile_protos(&["../proto/tsbt/v1/core.proto"], &["../proto"])?;
    Ok(())
}
