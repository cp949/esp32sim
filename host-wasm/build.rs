/// JIT이 만든 함수를 JS(`npm/src/jit.ts`)가 함수 표에 꽂는다. 표를 내놓지 않으면 오류 없이 느려진다.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=--export-table");
        println!("cargo:rustc-link-arg=--growable-table");
    }
}
