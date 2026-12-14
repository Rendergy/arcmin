fn main() {
    // The account service's address and public key (safe to publish: it only lets people ask
    // for and check their own sign-in codes). Kept in service.json; missing means "not set up".
    println!("cargo:rerun-if-changed=service.json");
    if let Ok(text) = std::fs::read_to_string("service.json") {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            for (field, var) in [("supabase_url", "ARCMIN_SUPABASE_URL"), ("supabase_key", "ARCMIN_SUPABASE_KEY")] {
                if let Some(v) = value[field].as_str().filter(|v| !v.is_empty()) {
                    println!("cargo:rustc-env={var}={v}");
                }
            }
        }
    }
    tauri_build::build()
}
