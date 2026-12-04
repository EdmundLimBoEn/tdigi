#!/usr/bin/env python3
"""Give GCC relative source filenames, including the Fortran preprocessing pass."""
import os
from pathlib import Path
import subprocess
import sys

args = [
    os.path.relpath(arg).replace(os.sep, "/")
    if Path(arg).is_absolute() and Path(arg).suffix.lower() in {".f", ".f90", ".f95", ".c", ".cpp", ".cxx", ".cc"}
    else arg
    for arg in sys.argv[1:]
]
sys.exit(subprocess.call(args))
