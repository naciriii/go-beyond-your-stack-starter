#!/usr/bin/env python3
"""Copy Claude Code session logs (.jsonl) into the repo with personal data removed.

- Drops account identifiers (accountUuid, organizationUuid) wherever they appear.
- Replaces the home directory with "~" and the local username with "user".
- Replaces every --redact string (e.g. your email) with "[redacted]".
- Fails if any redacted string, the home path or an account id survives.

Usage:
  python3 scripts/sanitize_session_logs.py \\
      --home /home/<you> --user <you> --redact <your-email> \\
      --out agent-logs/ ~/.claude/projects/<project>/*.jsonl ...

Nothing personal is stored in this script; pass it on the command line.
"""

import argparse
import json
import re
import sys
from pathlib import Path

DROP_KEYS = {"accountUuid", "organizationUuid"}


def strip_keys(value):
    if isinstance(value, dict):
        return {k: strip_keys(v) for k, v in value.items() if k not in DROP_KEYS}
    if isinstance(value, list):
        return [strip_keys(v) for v in value]
    return value


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--home", required=True, help="home directory to replace with ~")
    parser.add_argument("--user", required=True, help="local username to replace with 'user'")
    parser.add_argument("--keep", action="append", default=[],
                        help="words containing the username to leave alone (e.g. a public GitHub handle)")
    parser.add_argument("--redact", action="append", default=[], help="string to replace with [redacted]")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()

    keep = sorted(args.keep, key=len, reverse=True)
    # The username, but not inside any word listed in --keep.
    user_re = re.compile(
        "".join(f"(?!{re.escape(k[k.find(args.user):])})" for k in keep if args.user in k)
        + re.escape(args.user)
    )

    args.out.mkdir(parents=True, exist_ok=True)
    for src in args.logs:
        lines_out = []
        for line in src.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            text = json.dumps(strip_keys(json.loads(line)), ensure_ascii=False)
            for secret in args.redact:
                text = text.replace(secret, "[redacted]")
            text = text.replace(args.home, "~")
            text = user_re.sub("user", text)
            lines_out.append(text)

        out_text = "\n".join(lines_out) + "\n"
        leaks = [s for s in [*args.redact, args.home] if s in out_text]
        leaks += [k for k in DROP_KEYS if f'"{k}"' in out_text]
        if leaks:
            print(f"{src.name}: still contains {leaks}, not written", file=sys.stderr)
            return 1
        dest = args.out / src.name
        dest.write_text(out_text, encoding="utf-8")
        print(f"{src.name}: {len(lines_out)} entries -> {dest}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
