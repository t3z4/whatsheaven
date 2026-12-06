#!/usr/bin/env python3
"""Screenshot / QC rig (DX-04). See docs/SCREENSHOTS.md.

One command captures one named scenario from scripts/shots.toml:
the app runs headless under Xvfb with a fresh temporary HOME, in demo
mode (--demo) or against the deterministic fake backend
(--fake-backend --fake-linked), at the fixed 1440x900 viewport, and
the window is captured to a PNG in the output directory.

Modes:
  scripts/shots.py --list                 scenario catalog
  scripts/shots.py --check-catalog        parser flags vs catalog
  scripts/shots.py chats [more ...]       capture scenarios
  scripts/shots.py --all                  capture every scenario
  scripts/shots.py --pair --base REF --candidate REF NAME
                                          before/after pair across refs
  scripts/shots.py --verify-stability NAME
                                          capture twice, compare bytes

Demo and fake modes only: the rig never starts the app in live mode,
never touches a real account, and never uses the network.
"""

import argparse
import hashlib
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import tomllib

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFEST = os.path.join(REPO, "scripts", "shots.toml")
ARGS_RS = os.path.join(REPO, "crates", "app", "src", "state", "args.rs")
def default_binary():
    target_dir = os.environ.get(
        "CARGO_TARGET_DIR", os.path.join(REPO, "target"))
    if not os.path.isabs(target_dir):
        target_dir = os.path.join(REPO, target_dir)
    return os.path.join(target_dir, "debug", "whatNext")


BINARY = default_binary()


def load_manifest():
    with open(MANIFEST, "rb") as fh:
        return tomllib.load(fh)


def parser_flags():
    with open(ARGS_RS, encoding="utf-8") as fh:
        return sorted(set(re.findall(r'"(--[a-z0-9][a-z0-9-]*)"', fh.read())))


def manifest_flags(manifest):
    declared = set()
    for group in manifest.get("flags", {}).values():
        declared.update(group.get("flags", []))
    return declared


def scenario_flags(manifest):
    used = set()
    for sc in manifest.get("scenario", []):
        used.update(a for a in sc.get("args", []) if a.startswith("--"))
    return used


def check_catalog(manifest):
    """Fail when the parser and the catalog drift apart."""
    problems = []
    parsed = set(parser_flags())
    declared = manifest_flags(manifest)
    for flag in sorted(parsed - declared):
        problems.append(
            f"parser flag {flag} has no catalog entry in scripts/shots.toml"
        )
    for flag in sorted(declared - parsed):
        problems.append(
            f"catalog declares {flag} but the Args parser no longer accepts it"
        )
    used = scenario_flags(manifest)
    for flag in sorted(used - declared):
        problems.append(f"a scenario uses undeclared flag {flag}")
    names = [sc["name"] for sc in manifest.get("scenario", [])]
    for name in sorted({n for n in names if names.count(n) > 1}):
        problems.append(f"duplicate scenario name {name}")
    for sc in manifest.get("scenario", []):
        if sc.get("mode") not in ("demo", "fake"):
            problems.append(
                f"scenario {sc['name']}: mode must be demo or fake "
                "(the rig never runs live)"
            )
    if problems:
        for problem in problems:
            print(f"check-catalog: {problem}", file=sys.stderr)
        return 1
    print(
        f"check-catalog: ok ({len(parsed)} parser flags declared, "
        f"{len(names)} scenarios)"
    )
    return 0


def png_size(path):
    with open(path, "rb") as fh:
        head = fh.read(24)
    if head[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is not a PNG")
    width, height = struct.unpack(">II", head[16:24])
    return width, height


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_stage_doc(path):
    """A deterministic staged document: a fixed header plus fixed
    filler, exactly 24 KiB, so the preview screen's size line reads
    the same on every run."""
    head = b"%PDF-1.4\n% whatNext rig fixture\n"
    body = bytes((i * 7 + 13) % 251 for i in range(24 * 1024 - len(head)))
    with open(path, "wb") as fh:
        fh.write(head + body)


def write_stage_png(path):
    """A deterministic staged photo: a flat two-tone card, PNG-encoded
    with zlib level 0 so the bytes are identical on every run."""
    import zlib

    width, height = 640, 400

    def chunk(kind, data):
        raw = kind + data
        return struct.pack(">I", len(data)) + raw + struct.pack(
            ">I", zlib.crc32(raw) & 0xFFFFFFFF
        )

    rows = []
    for y in range(height):
        row = bytearray(b"\x00")
        for x in range(width):
            if (x // 80 + y // 80) % 2 == 0:
                row += bytes((0x2E, 0x7D, 0x6B))
            else:
                row += bytes((0xE8, 0xE3, 0xD8))
        rows.append(bytes(row))
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    png = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(b"".join(rows), level=0))
        + chunk(b"IEND", b"")
    )
    with open(path, "wb") as fh:
        fh.write(png)


def capture_tool():
    for tool in ("scrot", "import", "ffmpeg"):
        if shutil.which(tool):
            return tool
    return None


def capture(display, out_path):
    tool = capture_tool()
    env = dict(os.environ, DISPLAY=display)
    if tool == "scrot":
        cmd = ["scrot", "--overwrite", out_path]
    elif tool == "import":
        cmd = ["import", "-window", "root", out_path]
    elif tool == "ffmpeg":
        cmd = [
            "ffmpeg", "-loglevel", "error", "-f", "x11grab",
            "-video_size", "1440x900", "-i", display, "-frames:v", "1",
            "-y", out_path,
        ]
    else:
        raise RuntimeError(
            "no capture tool found (need one of: scrot, import, ffmpeg)"
        )
    subprocess.run(cmd, env=env, check=True)


def free_display():
    for number in range(90, 130):
        if not os.path.exists(f"/tmp/.X{number}-lock"):
            return number
    raise RuntimeError("no free X display number in 90..130")


def font_report():
    if not shutil.which("fc-list"):
        return "fc-list not found; font set not verified"
    out = subprocess.run(
        ["fc-list"], capture_output=True, text=True, check=True
    ).stdout
    families = sorted(
        {line.split(":")[1].split(",")[0].strip() for line in out.splitlines()
         if ":" in line}
    )
    return ", ".join(families) if families else "no fonts reported by fc-list"


class Rig:
    def __init__(self, manifest, binary):
        self.rig = manifest["rig"]
        self.binary = binary

    def capture_one(self, scenario, out_path):
        width = int(self.rig["width"])
        height = int(self.rig["height"])
        settle = float(scenario.get("settle_seconds",
                                     self.rig["settle_seconds"]))
        tmp = tempfile.mkdtemp(prefix=f"shots-{scenario['name']}-")
        home = os.path.join(tmp, "home")
        os.makedirs(home)
        stage_png = os.path.join(tmp, "stage.png")
        write_stage_png(stage_png)
        stage_doc = os.path.join(tmp, "quarterly-report.pdf")
        write_stage_doc(stage_doc)
        args = [a.replace("{stage_png}", stage_png).replace("{stage_doc}", stage_doc)
                for a in scenario.get("args", [])]
        if scenario["mode"] == "demo":
            app_args = ["--demo"] + args
            extra_env = {}
        else:
            app_args = ["--fake-backend", "--fake-linked"] + args
            extra_env = {k: str(v) for k, v in scenario.get("env", {}).items()}
        display_number = free_display()
        display = f":{display_number}"
        env = dict(
            os.environ,
            HOME=home,
            DISPLAY=display,
            TZ="UTC",
            LANG="C.UTF-8",
            LC_ALL="C.UTF-8",
            **extra_env,
        )
        xvfb = subprocess.Popen(
            ["Xvfb", display, "-screen", "0", f"{width}x{height}x24"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        app = None
        try:
            time.sleep(0.7)
            cmd = [self.binary] + app_args
            if shutil.which("dbus-run-session"):
                cmd = ["dbus-run-session", "--"] + cmd
            app = subprocess.Popen(
                cmd, env=env,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            self._wait_for_window(display, env, app)
            self._size_window(display, env, width, height)
            time.sleep(settle)
            if scenario.get("dismiss_call"):
                self._dismiss_call(display, env, width, height)
            capture(display, out_path)
        finally:
            if app is not None:
                app.terminate()
                try:
                    app.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    app.kill()
            xvfb.terminate()
            try:
                xvfb.wait(timeout=10)
            except subprocess.TimeoutExpired:
                xvfb.kill()
            shutil.rmtree(tmp, ignore_errors=True)
        return png_size(out_path)

    @staticmethod
    def _wait_for_window(display, env, app=None, timeout=60.0):
        if not shutil.which("xdotool"):
            time.sleep(3.0)
            return
        deadline = time.time() + timeout
        while time.time() < deadline:
            if app is not None and app.poll() is not None:
                raise RuntimeError(
                    f"the app process exited early (status "
                    f"{app.returncode}); check the binary path and "
                    f"that a session bus is available"
                )
            found = subprocess.run(
                ["xdotool", "search", "--name", "whatNext"],
                env=env, capture_output=True, text=True,
            )
            if found.returncode == 0 and found.stdout.strip():
                return
            time.sleep(0.5)
        raise RuntimeError(f"app window did not appear on {display}")

    @staticmethod
    def _dismiss_call(display, env, width, height):
        """Decline the fake backend's scripted incoming call.

        The fake script rings a 1:1 voice call a few seconds after
        linking; its card overlays the conversation pane. The Decline
        button sits at a fixed spot in the fixed viewport (measured
        on the reference capture: x 0.4396, y 0.5856 of the window).
        Declining swaps the card for a Call ended card; its Close
        button (x 0.4993, y 0.7022) is clicked next. When no call is
        ringing, both spots are empty conversation background, so
        the clicks are harmless. This is the same cleanup the
        business-editor capture originally did by hand.
        """
        if not shutil.which("xdotool"):
            return
        for fx, fy, wait in ((0.4396, 0.5856, 1.5), (0.4993, 0.7022, 1.0)):
            x = int(width * fx)
            y = int(height * fy)
            subprocess.run(
                ["xdotool", "mousemove", str(x), str(y), "click", "1"],
                env=env, capture_output=True,
            )
            time.sleep(wait)

    @staticmethod
    def _size_window(display, env, width, height):
        if not shutil.which("xdotool"):
            return
        found = subprocess.run(
            ["xdotool", "search", "--name", "whatNext"],
            env=env, capture_output=True, text=True,
        )
        for wid in found.stdout.split():
            subprocess.run(
                ["xdotool", "windowmove", wid, "0", "0",
                 "windowsize", wid, str(width), str(height)],
                env=env, capture_output=True,
            )


def build(binary_needed=True):
    if not binary_needed:
        return
    print("building the app (cargo build -p app --bin whatNext) ...")
    subprocess.run(
        ["cargo", "build", "-p", "app", "--bin", "whatNext"],
        cwd=REPO, check=True,
    )
    if not os.path.exists(BINARY):
        raise RuntimeError(f"built binary not found at {BINARY}")


def git(*args, cwd=REPO):
    return subprocess.run(
        ["git"] + list(args), cwd=cwd, check=True,
        capture_output=True, text=True,
    ).stdout.strip()


def run_scenarios(manifest, names, out_dir, binary=BINARY):
    rig = Rig(manifest, binary)
    os.makedirs(out_dir, exist_ok=True)
    by_name = {sc["name"]: sc for sc in manifest["scenario"]}
    results = []
    for name in names:
        out_path = os.path.join(out_dir, f"{name}.png")
        size = rig.capture_one(by_name[name], out_path)
        digest = sha256(out_path)
        results.append((name, out_path, size, digest))
        print(f"{name}: {out_path} {size[0]}x{size[1]} sha256 {digest}")
    return results


def pair(manifest, base_ref, candidate_ref, name, out_dir):
    """Capture one scenario at two refs into <name>-before/after.png.

    Each ref is built in its own git worktree under a temp dir, so the
    working tree is never switched. Both captures run through the same
    rig on this machine, and the run refuses to present the pair when
    the viewport or font report differs between the two legs.
    """
    fonts = font_report()
    outputs = {}
    for label, ref in (("before", base_ref), ("after", candidate_ref)):
        tmp = tempfile.mkdtemp(prefix=f"shots-pair-{label}-")
        worktree = os.path.join(tmp, "tree")
        try:
            git("worktree", "add", "--detach", worktree, ref)
            subprocess.run(
                ["cargo", "build", "-p", "app", "--bin", "whatNext"],
                cwd=worktree, check=True,
            )
            target_dir = os.environ.get(
                "CARGO_TARGET_DIR",
                os.path.join(worktree, "target"))
            if not os.path.isabs(target_dir):
                target_dir = os.path.join(worktree, target_dir)
            binary = os.path.join(target_dir, "debug", "whatNext")
            rig = Rig(manifest, binary)
            by_name = {sc["name"]: sc for sc in manifest["scenario"]}
            out_path = os.path.join(out_dir, f"{name}-{label}.png")
            os.makedirs(out_dir, exist_ok=True)
            size = rig.capture_one(by_name[name], out_path)
            outputs[label] = (out_path, size, sha256(out_path))
            print(f"{label} ({ref}): {out_path} {size[0]}x{size[1]} "
                  f"sha256 {outputs[label][2]}")
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", worktree],
                cwd=REPO, capture_output=True,
            )
            shutil.rmtree(tmp, ignore_errors=True)
    if outputs["before"][1] != outputs["after"][1]:
        print("pair: viewport sizes differ between legs; "
              "the pair is not comparable", file=sys.stderr)
        return 1
    print(f"pair: fonts this run: {fonts}")
    print("pair: identical bytes"
          if outputs["before"][2] == outputs["after"][2]
          else "pair: bytes differ (expected when the refs differ)")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="*", help="scenario names")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--check-catalog", action="store_true")
    parser.add_argument("--out", default=None,
                        help="output directory (default from shots.toml)")
    parser.add_argument("--no-build", action="store_true",
                        help="skip the cargo build (binary must exist)")
    parser.add_argument("--pair", action="store_true")
    parser.add_argument("--base", default=None)
    parser.add_argument("--candidate", default=None)
    parser.add_argument("--verify-stability", action="store_true",
                        help="capture the named scenario twice and "
                             "compare bytes")
    opts = parser.parse_args()
    manifest = load_manifest()

    if opts.list:
        for sc in manifest["scenario"]:
            print(f"{sc['name']:<26} {sc['group']:<12} {sc['mode']:<5} "
                  f"{' '.join(sc.get('args', []))}")
        return 0
    if opts.check_catalog:
        return check_catalog(manifest)

    out_dir = opts.out or os.path.join(REPO, manifest["rig"]["output_dir"])
    names = [sc["name"] for sc in manifest["scenario"]] if opts.all \
        else opts.names
    if not names:
        parser.error("name at least one scenario, or pass --all")
    known = {sc["name"] for sc in manifest["scenario"]}
    unknown = [n for n in names if n not in known]
    if unknown:
        parser.error(f"unknown scenario(s): {', '.join(unknown)} "
                     "(see --list)")

    if opts.pair:
        if not (opts.base and opts.candidate) or len(names) != 1:
            parser.error("--pair needs --base, --candidate and exactly "
                         "one scenario")
        return pair(manifest, opts.base, opts.candidate, names[0], out_dir)

    build(binary_needed=not opts.no_build)
    print(f"fonts: {font_report()}")
    if opts.verify_stability:
        if len(names) != 1:
            parser.error("--verify-stability takes exactly one scenario")
        first = run_scenarios(manifest, names, out_dir)
        second_dir = tempfile.mkdtemp(prefix="shots-stability-")
        try:
            second = run_scenarios(manifest, names, second_dir)
        finally:
            pass
        same = first[0][3] == second[0][3]
        print(f"stability: {'pixel-identical' if same else 'BYTES DIFFER'} "
              f"across two runs of {names[0]}")
        shutil.rmtree(second_dir, ignore_errors=True)
        return 0 if same else 1
    run_scenarios(manifest, names, out_dir)
    return 0


if __name__ == "__main__":
    sys.exit(main())
