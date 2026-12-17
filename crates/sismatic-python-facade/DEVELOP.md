# Development

This crate is the compiled driver behind `sismatic.direct`, published as the
`sismatic-native` package. Users install `sismatic` (in `clients/python`),
which depends on it where it is built; see that package's `hatch_build.py`.

This project uses Nix Flakes to provide a consistent development environment
across machines.

## Option A

For a fast inner loop, inside `nix develop`:

```console
maturin develop -m crates/sismatic-python-facade/Cargo.toml
pip install -e clients/python
```

The devShell idempotently creates a Python virtual environment (venv) called
"sis-venv" at the root directory, which ensures both the Flake dependencies and
Python utilities (python, pip) are on the PATH upon direnv activation. The two
commands above install the driver and the `sismatic` package into it, so that
`from sismatic.direct import Sis` works.

## Option B

`nix run .#build-wheel` drops portable `sismatic-native` wheels in `./dist`
(on Linux, one for glibc and one for musl), and `nix build .#python-wheel`
builds the pure `sismatic` wheel. Install both:

```console
nix build .#wheel                    # -> ./result/sismatic_native-*.whl (this machine only)
nix build .#python-wheel -o pure     # -> ./pure-dist/sismatic-*-py3-none-any.whl
python -m venv .venv && source .venv/bin/activate
pip install ./result/sismatic_native-*.whl ./pure-dist/sismatic-*.whl
```

## The type stub

`python/sismatic_native/__init__.pyi` is generated from the instruction
catalogs: `cargo run -p sismatic-python-facade --bin gen_stub`. `cargo test`
fails while it is stale. `sismatic`'s mypy check reads it, so `sismatic.direct`
is type-checked against the real signatures.
