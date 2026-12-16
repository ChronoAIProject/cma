"""Require successful build steps for both Web image architectures."""

import json
import os
from pathlib import Path
import sys

from web_job_evidence import successful_attempts


REQUIRED_STEPS = {
    "Image (web)": ("Build image for target platform",),
    "Image (web, ARM64)": ("Build image for target platform",),
}


def main():
    try:
        pages = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
        run_id = int(os.environ["GITHUB_RUN_ID"])
        attempt = int(os.environ["GITHUB_RUN_ATTEMPT"])
        successful_attempts(pages, run_id, attempt, REQUIRED_STEPS)
    except (IndexError, KeyError, OSError, TypeError, ValueError) as error:
        print(f"::error title=Web image build evidence incomplete::{error}")
        return 1
    print("PASS Web image builds for linux/amd64 and linux/arm64")
    return 0


if __name__ == "__main__":
    sys.exit(main())
