#!/usr/bin/env python3
"""BRIEF: Generate a crisp ~14-second looping terminal demo GIF (880x500) for Vargo's README.
Shows vargo doctor, cold --fast-dev RAM Guard savings, sub-second warm clean hardlink restore,
and multi-worktree deduplicated disk stats using real measured ripgrep numbers."""

from __future__ import annotations

from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

WIDTH, HEIGHT = 880, 410
TITLE_H = 38
PAD_X, PAD_Y = 26, 54
LINE_H = 24
FONT_SIZE = 15

BG = (13, 17, 23)
TITLE_BG = (22, 27, 34)
BORDER = (48, 54, 61)
STATUS_BG = (22, 27, 34)
TEXT = (230, 237, 243)
MUTED = (139, 148, 158)
CYAN = (56, 189, 248)
TEAL = (45, 212, 191)
GREEN = (63, 185, 80)
YELLOW = (242, 204, 96)
WHITE = (248, 250, 252)

FONT_REG_PATH = "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"
FONT_BOLD_PATH = "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf"


def load_fonts() -> tuple[ImageFont.FreeTypeFont, ImageFont.FreeTypeFont, ImageFont.FreeTypeFont]:
    reg = ImageFont.truetype(FONT_REG_PATH, FONT_SIZE)
    bold = ImageFont.truetype(FONT_BOLD_PATH, FONT_SIZE)
    small = ImageFont.truetype(FONT_BOLD_PATH, 13)
    return reg, bold, small


def draw_chrome(draw: ImageDraw.ImageDraw, small: ImageFont.FreeTypeFont, step_label: str) -> None:
    draw.rectangle([0, 0, WIDTH - 1, HEIGHT - 1], fill=BG, outline=BORDER, width=2)
    draw.rectangle([2, 2, WIDTH - 3, TITLE_H], fill=TITLE_BG)
    draw.line([2, TITLE_H, WIDTH - 3, TITLE_H], fill=BORDER, width=1)
    for idx, color in enumerate(((255, 95, 86), (255, 189, 46), (39, 201, 63))):
        cx = 22 + idx * 20
        draw.ellipse([cx - 6, 13, cx + 6, 25], fill=color)
    draw.text((WIDTH // 2 - 125, 11), "vargo v0.1.0  —  ripgrep workspace", font=small, fill=MUTED)
    draw.rectangle([2, HEIGHT - 32, WIDTH - 3, HEIGHT - 3], fill=STATUS_BG)
    draw.line([2, HEIGHT - 32, WIDTH - 3, HEIGHT - 32], fill=BORDER, width=1)
    draw.text((PAD_X, HEIGHT - 24), step_label, font=small, fill=TEAL)
    draw.text((WIDTH - 248, HEIGHT - 24), "zero daemon · 100% local", font=small, fill=MUTED)


def draw_segments(
    draw: ImageDraw.ImageDraw,
    y: int,
    segments: list[tuple[str, tuple[int, int, int], bool]],
    reg: ImageFont.FreeTypeFont,
    bold: ImageFont.FreeTypeFont,
) -> int:
    x = PAD_X
    for text, color, is_bold in segments:
        font = bold if is_bold else reg
        draw.text((x, y), text, font=font, fill=color)
        x += int(draw.textlength(text, font=font))
    return x


def render_frame(
    lines: list[list[tuple[str, tuple[int, int, int], bool]]],
    step_label: str,
    reg: ImageFont.FreeTypeFont,
    bold: ImageFont.FreeTypeFont,
    small: ImageFont.FreeTypeFont,
    cursor: bool = False,
) -> Image.Image:
    img = Image.new("RGB", (WIDTH, HEIGHT), BG)
    draw = ImageDraw.Draw(img)
    draw_chrome(draw, small, step_label)
    y = PAD_Y
    last_x = PAD_X
    for segs in lines[-13:]:
        last_x = draw_segments(draw, y, segs, reg, bold)
        y += LINE_H
    if cursor:
        cy = y - LINE_H if lines else PAD_Y
        draw.rectangle([last_x + 2, cy + 2, last_x + 11, cy + 19], fill=TEAL)
    return img


def prompt_line(cmd: str) -> list[tuple[str, tuple[int, int, int], bool]]:
    return [("> ", TEAL, True), ("ripgrep ", CYAN, True), ("$ ", MUTED, False), (cmd, WHITE, True)]


def add_typed_command(
    frames: list[Image.Image],
    durations: list[int],
    history: list[list[tuple[str, tuple[int, int, int], bool]]],
    cmd: str,
    step_label: str,
    reg: ImageFont.FreeTypeFont,
    bold: ImageFont.FreeTypeFont,
    small: ImageFont.FreeTypeFont,
) -> None:
    step = 2 if len(cmd) > 22 else 1
    for i in range(0, len(cmd) + 1, step):
        cur = history + [prompt_line(cmd[:i])]
        frames.append(render_frame(cur, step_label, reg, bold, small, cursor=True))
        durations.append(55)
    if len(cmd) % step != 0:
        cur = history + [prompt_line(cmd)]
        frames.append(render_frame(cur, step_label, reg, bold, small, cursor=True))
        durations.append(80)
    history.append(prompt_line(cmd))
    frames.append(render_frame(history, step_label, reg, bold, small, cursor=False))
    durations.append(220)


def add_output_lines(
    frames: list[Image.Image],
    durations: list[int],
    history: list[list[tuple[str, tuple[int, int, int], bool]]],
    output: list[list[tuple[str, tuple[int, int, int], bool]]],
    step_label: str,
    reg: ImageFont.FreeTypeFont,
    bold: ImageFont.FreeTypeFont,
    small: ImageFont.FreeTypeFont,
    hold_ms: int = 1600,
) -> None:
    for line in output:
        history.append(line)
        frames.append(render_frame(history, step_label, reg, bold, small, cursor=False))
        durations.append(120)
    durations[-1] = hold_ms


def build_demo_gif(out_path: Path) -> None:
    reg, bold, small = load_fonts()
    frames: list[Image.Image] = []
    durations: list[int] = []
    history: list[list[tuple[str, tuple[int, int, int], bool]]] = []

    # Scene 1: vargo doctor
    label1 = "1/4  Environment check (RAM Guard + fast linker)"
    add_typed_command(frames, durations, history, "vargo doctor", label1, reg, bold, small)
    add_output_lines(
        frames,
        durations,
        history,
        [
            [("vargo doctor (v0.1.0)", WHITE, True)],
            [("  cache_perms:  ", MUTED, False), ("ok (0700 owner-only)", GREEN, True)],
            [("  hardlinks:    ", MUTED, False), ("supported", GREEN, True)],
            [("  ram_guard:    ", MUTED, False), ("10 slots  (reserve=2048 MB, per_job=768 MB)", CYAN, False)],
            [("  linker:       ", MUTED, False), ("wild (auto-selected)", TEAL, True)],
            [],
        ],
        label1,
        reg,
        bold,
        small,
        hold_ms=1700,
    )

    # Scene 2: cold --fast-dev RAM savings
    label2 = "2/4  Cold build with Live RAM Guard (-52% RAM)"
    add_typed_command(frames, durations, history, "vargo build --fast-dev", label2, reg, bold, small)
    add_output_lines(
        frames,
        durations,
        history,
        [
            [("   Compiling ", GREEN, True), ("62 crates (ripgrep workspace) with RAM Guard...", TEXT, False)],
            [("    Finished ", GREEN, True), ("`dev` [unoptimized] in 3.93s", WHITE, True)],
            [("  Peak RAM:     ", MUTED, False), ("938 MiB ", GREEN, True), ("(-52% vs vanilla cargo 1,967 MiB)", YELLOW, False)],
            [("  CAS Stored:   ", MUTED, False), ("39 / 39 crates verified (BLAKE3, 0444 blobs)", CYAN, False)],
            [],
        ],
        label2,
        reg,
        bold,
        small,
        hold_ms=2000,
    )

    # Scene 3: warm clean rebuild
    history.clear()
    label3 = "3/4  Warm clean rebuild after rm -rf target (25x faster)"
    add_typed_command(frames, durations, history, "rm -rf target && vargo build --release", label3, reg, bold, small)
    add_output_lines(
        frames,
        durations,
        history,
        [
            [("   Restoring ", TEAL, True), ("39 / 39 crates via zero-copy hardlinks...", TEXT, False)],
            [("    Finished ", GREEN, True), ("`release` [optimized] in ", WHITE, True), ("0.23s", GREEN, True)],
            [("  Speedup:      ", MUTED, False), ("25.0x faster ", GREEN, True), ("(vs vanilla cargo 5.77s)", YELLOW, False)],
            [("  Integrity:    ", MUTED, False), ("100% BLAKE3 verified before link", CYAN, False)],
            [],
        ],
        label3,
        reg,
        bold,
        small,
        hold_ms=2200,
    )

    # Scene 4: multi-worktree disk stats
    label4 = "4/4  Multi-worktree disk deduplication (-67.5% disk)"
    add_typed_command(frames, durations, history, "vargo stats ./target ../wt-b/target ../wt-c/target", label4, reg, bold, small)
    add_output_lines(
        frames,
        durations,
        history,
        [
            [("  Logical size (3 worktrees):   ", MUTED, False), ("1,100 MiB", TEXT, False)],
            [("  Physical disk (unique inodes):", MUTED, False), ("  358 MiB ", GREEN, True), ("(-67.5% disk saved)", YELLOW, True)],
            [("  Kill switch anytime:          ", MUTED, False), ("VARGO_DISABLE=1 vargo ...", CYAN, False)],
        ],
        label4,
        reg,
        bold,
        small,
        hold_ms=2800,
    )

    pal_frames = [f.quantize(colors=128, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE) for f in frames]
    out_path.parent.mkdir(parents=True, exist_ok=True)
    pal_frames[0].save(
        out_path,
        save_all=True,
        append_images=pal_frames[1:],
        duration=durations,
        loop=0,
        optimize=True,
    )


if __name__ == "__main__":
    root = Path(__file__).resolve().parent
    build_demo_gif(root / "vargo-demo.gif")
    print(f"Wrote {root / 'vargo-demo.gif'}")
