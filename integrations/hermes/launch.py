"""Start the pinned Warlock server using the active Hermes profile's paths."""

import os
from pathlib import Path
import subprocess
import sys


WARLOCK_VERSION = "0.4.0"


def directory(variable):
    path = Path(os.environ.get(variable, ""))
    if not path.is_absolute() or not path.is_dir():
        raise ValueError(f"Set {variable} to an existing absolute directory.")
    return path.resolve()


def main():
    try:
        bundle = directory("WARLOCK_HOME")
        repo = directory("WARLOCK_REPO")
        data = directory("PLUGIN_DATA")
        if (bundle / "VERSION").read_text(encoding="utf-8").strip() != WARLOCK_VERSION:
            raise ValueError(f"WARLOCK_HOME must point to the Warlock v{WARLOCK_VERSION} bundle.")
        executable = bundle / "bin" / ("warlock-mcp.exe" if os.name == "nt" else "warlock-mcp")
        version = subprocess.check_output(
            [str(executable), "--version"], cwd=data, encoding="utf-8", timeout=10,
        ).strip()
        if version != f"warlock-mcp {WARLOCK_VERSION}":
            raise ValueError(f"Expected warlock-mcp {WARLOCK_VERSION}, got {version!r}.")

        command = [
            str(executable), "--repo", str(repo), "--data-dir", str(data), "--bundle", str(bundle),
        ]
        for variable, option in (
            ("WARLOCK_CONSUMER_PRESETS", "--consumer-presets"),
            ("WARLOCK_EMBEDDING_ENDPOINT", "--embedding-endpoint"),
        ):
            if value := os.environ.get(variable):
                command.extend((option, value))
        return subprocess.call(command, cwd=data)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Warlock for Hermes: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
