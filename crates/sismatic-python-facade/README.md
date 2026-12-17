# sismatic-native

The compiled driver behind
[`sismatic.direct`](https://pypi.org/project/sismatic/), which drives Extron SIS
recorders directly over SSH. It is a thin layer over the Rust crate
[`sismatic-core`](https://github.com/metzenseifner/sismatic/tree/main/crates/sismatic-core),
shipped as `abi3` wheels for CPython 3.10+.

**Install [`sismatic`](https://pypi.org/project/sismatic/) instead.** It depends
on this package, at exactly its own version, on every platform this package is
built for, and it is where the API is documented:

```console
pip install sismatic
```

```py
from sismatic.direct import Sis
```

This package is separate only because a wheel is either pure Python or built
for one platform, and `sismatic`'s HTTP client must install everywhere.

## License

ECL-2.0. Part of the [sismatic](https://github.com/metzenseifner/sismatic)
workspace.
