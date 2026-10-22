"""Génère les icônes PNG de l'application."""

from __future__ import annotations

from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "web" / "icons"
SCALE = 1024


def distance_grid(size: int, center: tuple[float, float]) -> np.ndarray:
    y, x = np.mgrid[0:size, 0:size].astype(np.float32)
    return np.sqrt((x - center[0] * size) ** 2 + (y - center[1] * size) ** 2)


def gradient(
    size: int,
    center: tuple[float, float],
    radius: float,
    stops: list[tuple[float, tuple[int, int, int]]],
) -> np.ndarray:
    distance = np.clip(distance_grid(size, center) / (radius * size), 0.0, 1.0)
    positions = np.array([stop[0] for stop in stops], dtype=np.float32)
    colors = np.array([stop[1] for stop in stops], dtype=np.float32)
    output = np.zeros((size, size, 3), dtype=np.float32)
    for channel in range(3):
        output[..., channel] = np.interp(distance, positions, colors[:, channel])
    return output


def bezier(points: list[tuple[float, float]], steps: int = 48) -> list[tuple[float, float]]:
    (x0, y0), (x1, y1), (x2, y2) = points
    samples = []
    for index in range(steps + 1):
        value = index / steps
        inverse = 1 - value
        samples.append(
            (
                inverse * inverse * x0 + 2 * inverse * value * x1 + value * value * x2,
                inverse * inverse * y0 + 2 * inverse * value * y1 + value * value * y2,
            )
        )
    return samples


def render(size: int, maskable: bool = False) -> Image.Image:
    background = gradient(
        size,
        (0.28, 0.16),
        1.4,
        [(0.0, (30, 30, 33)), (0.55, (19, 19, 21)), (1.0, (12, 12, 13))],
    )
    glow = np.clip(1.0 - distance_grid(size, (0.5, 0.52)) / (0.62 * size), 0.0, 1.0) ** 2.2
    background = background * (1.0 - glow[..., None] * 0.45) + np.array(
        (242, 112, 93), dtype=np.float32
    ) * (glow[..., None] * 0.16)

    core = 0.4 if maskable else 0.455
    sphere = gradient(
        size,
        (0.37, 0.3),
        core * 1.1,
        [
            (0.0, (255, 245, 224)),
            (0.16, (255, 211, 141)),
            (0.42, (249, 165, 91)),
            (0.7, (231, 119, 80)),
            (0.9, (196, 82, 65)),
            (1.0, (150, 60, 52)),
        ],
    )

    radial = distance_grid(size, (0.5, 0.5))
    sphere_alpha = np.clip((core * size - radial) / 1.4, 0.0, 1.0)[..., None]
    image_array = background * (1 - sphere_alpha) + sphere * sphere_alpha
    alpha = np.full((size, size, 1), 255.0, dtype=np.float32)
    image = Image.fromarray(
        np.clip(np.concatenate([image_array, alpha], axis=2), 0, 255).astype(np.uint8),
        "RGBA",
    )

    face = ImageDraw.Draw(image)
    eye_y = size * 0.468
    eye_rx = size * 0.031
    eye_ry = size * 0.039
    for offset in (-0.078, 0.078):
        eye_x = size * (0.5 + offset)
        face.ellipse(
            (eye_x - eye_rx, eye_y - eye_ry, eye_x + eye_rx, eye_y + eye_ry),
            fill=(55, 21, 16, 238),
        )
        face.ellipse(
            (
                eye_x - eye_rx * 0.25,
                eye_y - eye_ry * 0.82,
                eye_x + eye_rx * 0.5,
                eye_y - eye_ry * 0.18,
            ),
            fill=(255, 246, 230, 170),
        )

    mouth = bezier(
        [
            (size * 0.448, size * 0.552),
            (size * 0.5, size * 0.606),
            (size * 0.552, size * 0.552),
        ]
    )
    face.line(mouth, fill=(55, 21, 16, 205), width=max(2, int(size * 0.018)), joint="curve")

    if size != 512:
        image = image.resize((512, 512), Image.LANCZOS)
    return image


def rounded(image: Image.Image, radius_ratio: float = 0.23) -> Image.Image:
    size = image.size[0]
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, size - 1, size - 1), radius=int(size * radius_ratio), fill=255
    )
    output = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    output.paste(image, (0, 0), mask)
    return output


def main() -> None:
    OUTPUT.mkdir(parents=True, exist_ok=True)
    base = rounded(render(SCALE), 0.23)
    base.resize((512, 512), Image.LANCZOS).save(OUTPUT / "icon-512.png")
    base.resize((192, 192), Image.LANCZOS).save(OUTPUT / "icon-192.png")
    base.resize((180, 180), Image.LANCZOS).save(OUTPUT / "apple-touch-icon.png")
    render(SCALE, maskable=True).resize((512, 512), Image.LANCZOS).save(
        OUTPUT / "icon-maskable-512.png"
    )
    print(f"icônes écrites dans {OUTPUT}")


if __name__ == "__main__":
    main()
