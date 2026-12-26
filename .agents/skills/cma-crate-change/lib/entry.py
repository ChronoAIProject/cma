"""Start the single contributor command through the selected Python interpreter."""

from pathlib import Path
import sys

from cli import main

if __name__ == "__main__":
    sys.exit(main(Path(__file__).resolve().parents[1]))
