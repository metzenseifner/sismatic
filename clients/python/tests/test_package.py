"""The shape of the `sismatic` package: what each half loads, and what an old
import is told.

Each case runs in a fresh interpreter, because what matters is which modules
an import loads, and an interpreter that already imported the driver would
hide that.
"""

from __future__ import annotations

import subprocess
import sys
import textwrap

import pytest

from sismatic import _platforms


def run(code: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-c", textwrap.dedent(code)], capture_output=True, text=True
    )


def driver_installed() -> bool:
    return run("import sismatic_native").returncode == 0


def test_the_client_never_loads_the_driver() -> None:
    result = run(
        """
        import sys
        import sismatic, sismatic.client
        from sismatic import Client
        assert "sismatic_native" not in sys.modules, "the client loaded the driver"
        assert "sismatic.direct" not in sys.modules, "the client loaded sismatic.direct"
        """
    )
    assert result.returncode == 0, result.stderr


def test_an_old_top_level_name_points_at_its_new_home() -> None:
    result = run(
        """
        import sismatic
        try:
            sismatic.Sis
        except AttributeError as e:
            print(e)
        else:
            raise SystemExit("sismatic.Sis still resolves")
        """
    )
    assert result.returncode == 0, result.stderr
    assert "sismatic.direct.Sis" in result.stdout


def test_without_the_driver_direct_says_why_and_the_client_still_works() -> None:
    # `None` in sys.modules makes the import fail as if it were not installed.
    result = run(
        """
        import sys
        sys.modules["sismatic_native"] = None
        from sismatic import Client
        try:
            import sismatic.direct
        except ImportError as e:
            print(e)
        else:
            raise SystemExit("sismatic.direct imported without the driver")
        """
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout.startswith("sismatic.direct: "), result.stdout


@pytest.mark.skipif(not driver_installed(), reason="sismatic-native is not installed")
def test_with_the_driver_direct_exports_it() -> None:
    result = run(
        """
        from sismatic.direct import Alarm, RecordingEvent, Sis
        assert Sis.__module__ == "sismatic.direct", Sis.__module__
        print(Sis.__name__, Alarm.__name__, RecordingEvent.__name__)
        """
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout.split() == ["Sis", "Alarm", "RecordingEvent"]


def test_the_marker_holds_exactly_on_the_listed_platforms() -> None:
    assert _platforms.supported("linux", "x86_64", "CPython")
    assert _platforms.supported("darwin", "arm64", "CPython")
    assert not _platforms.supported("darwin", "x86_64", "CPython")
    assert not _platforms.supported("win32", "AMD64", "CPython")
    assert not _platforms.supported("linux", "x86_64", "PyPy")
    marker = _platforms.marker()
    for system, machine in _platforms.PLATFORMS:
        assert f"(sys_platform == '{system}' and platform_machine == '{machine}')" in marker
