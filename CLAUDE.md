# Hydra: instruções para agentes

## Compilação

- Enquanto estiver validando uma mudança, compile no perfil dev (sem `--release`): `cargo build -p hydra-gpui`, `cargo run -p hydra-gpui`, `cargo test -p <crate>`. O release recompila com ThinLTO e ocupa a máquina (M1, 16 GB) por muito mais tempo.
- `tools/bundle.sh` sempre compila em `--release`: rode só na validação final ou na entrega do `.app`.
- Limite os jobs para a máquina continuar usável: `CARGO_BUILD_JOBS=4`.
- Um build pesado por vez na máquina (ver `~/Projects/CLAUDE.md`).
