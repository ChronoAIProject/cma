"""Check the immutable Web controller and report only the disabled retry result."""
import base64
import os

import yaml

from staging_cd_app_metadata import REPOSITORY, github_reader, resolve_app_commit
from staging_cd_checkout import prepare_app
from staging_cd_common import matches, require
from staging_cd_runtime import run_private
from staging_cd_scan_review import check as check_scan


def verify(env, masker, *, reader_factory=github_reader):
    revision = env.get("CD_INFRA_REF")
    token = env.get("CD_INFRA_TOKEN")
    if (revision == "" and env.get("GITHUB_EVENT_NAME") == "push"
            and env.get("GITHUB_WORKFLOW") == "Verify the protected staging Web retry controller"):
        # A direct verification push has no caller supplying the release revision.
        revision = resolve_app_commit(token, "main", masker, reader_factory=reader_factory)
        env = {**env, "CD_INFRA_REF": revision}
    require(matches(r"[0-9a-f]{40}", revision), "Web controller requires an immutable revision")
    masker(token)
    check_scan({**env, "CD_INFRA_REVISION": revision}, masker, reader_factory)
    read = reader_factory(token)
    response = read(f"repos/{REPOSITORY}/contents/staging/config.yaml?ref={revision}")
    content = response.get("content")
    require(response.get("type") == "file" and response.get("encoding") == "base64"
            and isinstance(content, str) and 0 < len(content) <= 65536,
            "Web controller configuration could not be read")
    config = yaml.compose(base64.b64decode("".join(content.splitlines()), validate=True),
                          Loader=yaml.SafeLoader)
    require(isinstance(config, yaml.MappingNode), "Web controller configuration is invalid")
    flags = [value for key, value in config.value
             if isinstance(key, yaml.ScalarNode) and key.value == "web_prepared_retry_enabled"]
    require(len(flags) == 1 and isinstance(flags[0], yaml.ScalarNode)
            and flags[0].tag == "tag:yaml.org,2002:bool" and flags[0].value == "false",
            "Prepared Web retry must be explicitly disabled")
    return prepare_app(env, masker, lambda token, ref, mask: resolve_app_commit(
        token, ref, mask, reader_factory=reader_factory))


if __name__ == "__main__":
    raise SystemExit(run_private(lambda masker: verify(os.environ, masker), None,
                                 subject="web-prepared-retry-disabled"))
