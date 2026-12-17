"""The compiled driver behind `sismatic.direct`. Import that instead."""

from .sismatic_native import *  # noqa: F403

__doc__ = sismatic_native.__doc__  # type: ignore[name-defined]  # noqa: F405
if hasattr(sismatic_native, "__all__"):  # type: ignore[name-defined]  # noqa: F405
    __all__ = sismatic_native.__all__  # type: ignore[name-defined]  # noqa: F405
