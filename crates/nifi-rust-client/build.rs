use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let out_dir = std::env::var("OUT_DIR")?;

    // The specs ship inside the nifi-openapi-gen crate. The helper finds them for
    // a path dependency as well as for the crate from the registry.
    let specs_dir = nifi_openapi_gen::specs_dir();
    let specs_dir = specs_dir
        .canonicalize()
        .map_err(|e| format!("Cannot find specs dir {}: {e}", specs_dir.display()))?;

    nifi_openapi_gen::build_api::generate_client(&specs_dir, Path::new(&out_dir));

    println!("cargo::rerun-if-changed={}", specs_dir.display());
    println!("cargo::rerun-if-changed=build.rs");

    Ok(())
}
