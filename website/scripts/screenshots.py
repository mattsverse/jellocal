#!/usr/bin/env python3
"""Captures real headless screenshots of Jellocal using Rune's --snap CLI.

Seeds a temporary JELLOCAL_DATA_DIR with a demo library of Blender Open Movies,
runs a local mock Jellyfin HTTP server, and invokes the compiled `jellocal` binary
headlessly in the dark theme (the site letterboxes it in both of its own themes).
Outputs PNGs into website/public/screens/.
"""

from __future__ import annotations

import http.server
import json
import os
import socketserver
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
OUT_DIR = REPO_ROOT / "website" / "public" / "screens"
SERVER_ID = "home-cinema"
USER_ID = "user-matteo"
TAG = "v1"

# Demo catalog based on Blender Open Movies (CC-BY, public open cinema).
MOVIES = [
    {
        "id": "mov-sintel",
        "name": "Sintel",
        "year": 2010,
        "runtime_min": 15,
        "rating": 7.5,
        "critic": 88,
        "official_rating": "PG",
        "tagline": "A lonely young woman searches for the dragon she once called friend.",
        "overview": (
            "Sintel is a solitary wanderer crossing a vast, windswept continent in search of "
            "Scales, the baby dragon she rescued and raised before it was taken from her. "
            "Guided by a shaman's warning, her quest leads to a hidden cavern where memory "
            "and time collide."
        ),
        "genres": ["Animation", "Fantasy", "Adventure"],
        "studios": ["Blender Institute"],
        "palette": ("#2b1218", "#7d2927", "#f2a65a", "#170b14"),
        "motif": "mountain",
        "downloaded": True,
        "size_bytes": 1_520_000_000,
        "position_secs": 520.0,
        "quality": "original",
        "people": [
            ("p-halina", "Halina Reijn", "Sintel", "Actor", "#6b3a4a", "#f2b880"),
            ("p-thom", "Thom Hoffman", "Shaman", "Actor", "#2f3d56", "#a8c5e5"),
            ("p-colin", "Colin Levy", None, "Director", "#3b3054", "#c3b1f0"),
            ("p-ton", "Ton Roosendaal", None, "Producer", "#213f47", "#88d4cf"),
            ("p-jan", "Jan Morgenstern", None, "Composer", "#4b3828", "#e8c494"),
        ],
    },
    {
        "id": "mov-tears",
        "name": "Tears of Steel",
        "year": 2012,
        "runtime_min": 12,
        "rating": 6.4,
        "critic": 76,
        "official_rating": "PG-13",
        "tagline": "To save the future, they have to rewrite a single heartbreak.",
        "overview": (
            "In an apocalyptic Amsterdam overrun by cybernetic machines, a band of scientists "
            "and warriors gather inside the Oude Kerk to recreate a crucial moment from the past "
            "before the city falls."
        ),
        "genres": ["Sci-Fi", "Action"],
        "studios": ["Blender Institute"],
        "palette": ("#0c1a2e", "#1e4b75", "#7fd1ff", "#090f1d"),
        "motif": "skyline",
        "downloaded": True,
        "size_bytes": 2_180_000_000,
        "position_secs": 240.0,
        "quality": "original",
        "people": [
            ("p-derek", "Derek de Lint", "Old Thom", "Actor", "#273752", "#9ec4f5"),
            ("p-ian", "Ian Hubert", None, "Director", "#2d3b42", "#9ed8c4"),
        ],
    },
    {
        "id": "mov-spring",
        "name": "Spring",
        "year": 2019,
        "runtime_min": 8,
        "rating": 7.8,
        "critic": 92,
        "official_rating": "G",
        "tagline": "Every season must yield to the next.",
        "overview": (
            "A young shepherdess and her loyal dog venture into an ancient, frozen forest "
            "above the clouds to confront dormant spirits and awaken the cycle of spring."
        ),
        "genres": ["Animation", "Fantasy"],
        "studios": ["Blender Studio"],
        "palette": ("#10262b", "#2a5d61", "#9fe8d0", "#0b171b"),
        "motif": "forest",
        "downloaded": True,
        "size_bytes": 980_000_000,
        "position_secs": 0.0,
        "quality": "1080p-10",
        "people": [
            ("p-andy", "Andy Goralczyk", None, "Director", "#244347", "#9edfd6"),
        ],
    },
    {
        "id": "mov-charge",
        "name": "Charge",
        "year": 2022,
        "runtime_min": 5,
        "rating": 7.6,
        "critic": 90,
        "official_rating": "PG",
        "tagline": "Power is never free.",
        "overview": (
            "In an energy-starved industrial fortress, an impoverished scavenger breaks into "
            "a heavily guarded battery vault and faces the relentless automaton watching over it."
        ),
        "genres": ["Sci-Fi", "Animation", "Thriller"],
        "studios": ["Blender Studio"],
        "palette": ("#1b1629", "#4f326e", "#b698ff", "#0e0c18"),
        "motif": "orb",
        "downloaded": True,
        "size_bytes": 740_000_000,
        "position_secs": 180.0,
        "quality": "original",
        "people": [
            ("p-hjalti", "Hjalti Hjalmarsson", None, "Director", "#372c54", "#c5b0ff"),
        ],
    },
    {
        "id": "mov-cosmos",
        "name": "Cosmos Laundromat",
        "year": 2015,
        "runtime_min": 12,
        "rating": 7.4,
        "critic": 86,
        "official_rating": "PG-13",
        "tagline": "One sheep. Infinite lifetimes.",
        "overview": (
            "On a desolate island, a melancholy sheep meets a mysterious salesman offering the "
            "gift of a lifetime—literally—for a few unforgettable minutes."
        ),
        "genres": ["Animation", "Comedy", "Sci-Fi"],
        "studios": ["Blender Institute"],
        "palette": ("#13223b", "#2d5d8c", "#9fd0ff", "#0c1424"),
        "motif": "waves",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-bunny",
        "name": "Big Buck Bunny",
        "year": 2008,
        "runtime_min": 10,
        "rating": 6.9,
        "critic": 82,
        "official_rating": "G",
        "tagline": "A gentle giant pushes back.",
        "overview": (
            "A sunny meadow morning turns chaotic when three mischievous rodents torment a "
            "peace-loving giant rabbit until he decides to teach them a lesson."
        ),
        "genres": ["Animation", "Comedy"],
        "studios": ["Blender Institute"],
        "palette": ("#1d3118", "#477531", "#c5eb7c", "#101b0e"),
        "motif": "meadow",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-sprite",
        "name": "Sprite Fright",
        "year": 2021,
        "runtime_min": 10,
        "rating": 7.3,
        "critic": 85,
        "official_rating": "PG",
        "tagline": "Never disturb the mushrooms.",
        "overview": (
            "When a rowdy group of 1980s teenagers trek into an isolated British forest, "
            "they discover peaceful woodland sprites who become surprisingly fierce defenders."
        ),
        "genres": ["Animation", "Comedy", "Horror"],
        "studios": ["Blender Studio"],
        "palette": ("#21152c", "#6c2e59", "#ff9ec4", "#120c1a"),
        "motif": "forest",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-agent",
        "name": "Agent 327",
        "year": 2017,
        "runtime_min": 4,
        "rating": 7.7,
        "critic": 91,
        "official_rating": "PG-13",
        "tagline": "Just a quick trim.",
        "overview": (
            "Dutch secret agent Hendrik IJzerbroot walks into a quiet Amsterdam barbershop "
            "only to find himself ambushed in a kinetic close-quarters showdown."
        ),
        "genres": ["Animation", "Action"],
        "studios": ["Blender Institute"],
        "palette": ("#281812", "#754424", "#ffca7a", "#140d0a"),
        "motif": "skyline",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-wingit",
        "name": "Wing It!",
        "year": 2023,
        "runtime_min": 5,
        "rating": 7.5,
        "critic": 89,
        "official_rating": "G",
        "tagline": "Gravity is only a suggestion.",
        "overview": (
            "An overly confident dog attempts to build a backyard rocket while his level-headed "
            "cat tries to keep the neighborhood intact."
        ),
        "genres": ["Animation", "Comedy"],
        "studios": ["Blender Studio"],
        "palette": ("#152542", "#2d6099", "#9edcff", "#0d1629"),
        "motif": "orb",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-glass",
        "name": "Glass Half",
        "year": 2015,
        "runtime_min": 3,
        "rating": 7.1,
        "critic": 84,
        "official_rating": "G",
        "tagline": "Two critics, one gallery.",
        "overview": (
            "Two rival art enthusiasts tour a modern gallery, competing to out-interpret every "
            "piece on display."
        ),
        "genres": ["Animation", "Comedy"],
        "studios": ["Blender Institute"],
        "palette": ("#231b2e", "#5b3f73", "#e0b3ff", "#130f1a"),
        "motif": "waves",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-elephants",
        "name": "Elephants Dream",
        "year": 2006,
        "runtime_min": 11,
        "rating": 6.7,
        "critic": 79,
        "official_rating": "PG",
        "tagline": "The machine knows no bounds.",
        "overview": (
            "Two companions wander through a cavernous, surreal clockwork machine, arguing over "
            "whether the vast architecture around them is real or imagined."
        ),
        "genres": ["Animation", "Sci-Fi"],
        "studios": ["Blender Institute"],
        "palette": ("#1b212c", "#3b4c63", "#b8cde8", "#0e1218"),
        "motif": "skyline",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
    {
        "id": "mov-hero",
        "name": "Hero",
        "year": 2018,
        "runtime_min": 4,
        "rating": 7.2,
        "critic": 85,
        "official_rating": "G",
        "tagline": "Every quest needs a spark.",
        "overview": (
            "A bold young adventurer races down a treacherous canyon to recover a stolen relic "
            "before the bridge collapses behind him."
        ),
        "genres": ["Animation", "Adventure"],
        "studios": ["Blender Studio"],
        "palette": ("#2b1d12", "#824d23", "#ffd08a", "#170f09"),
        "motif": "mountain",
        "downloaded": False,
        "size_bytes": 0,
        "position_secs": 0.0,
        "quality": "original",
        "people": [],
    },
]

LIBRARIES = [
    {"id": "lib-movies", "name": "Movies", "collection_type": "movies", "palette": ("#151c38", "#324d8c", "#8fb4ff", "#0c1021")},
    {"id": "lib-shows", "name": "TV Shows", "collection_type": "tvshows", "palette": ("#23173a", "#563487", "#a98bff", "#120c21")},
    {"id": "lib-music", "name": "Music", "collection_type": "music", "palette": ("#132a30", "#225c6b", "#7ce2d4", "#0b181c")},
]


def motif_svg(motif: str, w: int, h: int, accent: str, mid: str) -> str:
    if motif == "mountain":
        return f"""
        <circle cx="{int(w*0.72)}" cy="{int(h*0.26)}" r="{int(min(w,h)*0.18)}" fill="{accent}" fill-opacity="0.28"/>
        <path d="M0 {int(h*0.72)} L{int(w*0.28)} {int(h*0.44)} L{int(w*0.52)} {int(h*0.64)} L{int(w*0.78)} {int(h*0.38)} L{w} {int(h*0.6)} L{w} {h} L0 {h} Z" fill="{mid}" fill-opacity="0.55"/>
        <path d="M0 {int(h*0.84)} L{int(w*0.35)} {int(h*0.6)} L{int(w*0.66)} {int(h*0.76)} L{w} {int(h*0.56)} L{w} {h} L0 {h} Z" fill="#000000" fill-opacity="0.45"/>
        """
    if motif == "skyline":
        return f"""
        <circle cx="{int(w*0.3)}" cy="{int(h*0.28)}" r="{int(min(w,h)*0.22)}" fill="{accent}" fill-opacity="0.22"/>
        <g fill="#000000" fill-opacity="0.45">
          <rect x="{int(w*0.06)}" y="{int(h*0.52)}" width="{int(w*0.14)}" height="{int(h*0.5)}"/>
          <rect x="{int(w*0.24)}" y="{int(h*0.38)}" width="{int(w*0.16)}" height="{int(h*0.65)}"/>
          <rect x="{int(w*0.46)}" y="{int(h*0.46)}" width="{int(w*0.18)}" height="{int(h*0.55)}"/>
          <rect x="{int(w*0.68)}" y="{int(h*0.34)}" width="{int(w*0.2)}" height="{int(h*0.7)}"/>
        </g>
        <line x1="0" y1="{int(h*0.72)}" x2="{w}" y2="{int(h*0.58)}" stroke="{accent}" stroke-opacity="0.35" stroke-width="2"/>
        """
    if motif == "forest":
        return f"""
        <circle cx="{int(w*0.5)}" cy="{int(h*0.32)}" r="{int(min(w,h)*0.24)}" fill="{accent}" fill-opacity="0.22"/>
        <path d="M{int(w*0.18)} {h} L{int(w*0.26)} {int(h*0.42)} L{int(w*0.34)} {h} Z" fill="#000000" fill-opacity="0.42"/>
        <path d="M{int(w*0.56)} {h} L{int(w*0.68)} {int(h*0.35)} L{int(w*0.80)} {h} Z" fill="#000000" fill-opacity="0.48"/>
        <path d="M{int(w*0.36)} {h} L{int(w*0.46)} {int(h*0.50)} L{int(w*0.56)} {h} Z" fill="{mid}" fill-opacity="0.6"/>
        """
    if motif == "orb":
        return f"""
        <circle cx="{int(w*0.55)}" cy="{int(h*0.42)}" r="{int(min(w,h)*0.28)}" fill="{accent}" fill-opacity="0.25"/>
        <circle cx="{int(w*0.55)}" cy="{int(h*0.42)}" r="{int(min(w,h)*0.16)}" fill="none" stroke="{accent}" stroke-opacity="0.65" stroke-width="3"/>
        <circle cx="{int(w*0.55)}" cy="{int(h*0.42)}" r="{int(min(w,h)*0.08)}" fill="{accent}" fill-opacity="0.5"/>
        """
    if motif == "meadow":
        return f"""
        <circle cx="{int(w*0.74)}" cy="{int(h*0.24)}" r="{int(min(w,h)*0.16)}" fill="{accent}" fill-opacity="0.32"/>
        <ellipse cx="{int(w*0.25)}" cy="{int(h*0.86)}" rx="{int(w*0.55)}" ry="{int(h*0.26)}" fill="{mid}" fill-opacity="0.5"/>
        <ellipse cx="{int(w*0.78)}" cy="{int(h*0.92)}" rx="{int(w*0.55)}" ry="{int(h*0.26)}" fill="#000000" fill-opacity="0.38"/>
        """
    return f"""
    <path d="M0 {int(h*0.62)} Q{int(w*0.25)} {int(h*0.48)} {int(w*0.5)} {int(h*0.62)} T{w} {int(h*0.58)} L{w} {h} L0 {h} Z" fill="{mid}" fill-opacity="0.55"/>
    <path d="M0 {int(h*0.76)} Q{int(w*0.3)} {int(h*0.64)} {int(w*0.6)} {int(h*0.78)} T{w} {int(h*0.72)} L{w} {h} L0 {h} Z" fill="#000000" fill-opacity="0.45"/>
    <circle cx="{int(w*0.68)}" cy="{int(h*0.28)}" r="{int(min(w,h)*0.15)}" fill="{accent}" fill-opacity="0.32"/>
    """


def render_svg_to_png(svg: str, out_path: Path, width: int, height: int) -> None:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile("w", suffix=".svg", delete=False) as f:
        f.write(svg)
        svg_path = Path(f.name)
    try:
        subprocess.run(
            ["resvg", "--width", str(width), "--height", str(height), str(svg_path), str(out_path)],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    finally:
        svg_path.unlink(missing_ok=True)


def render_poster(movie: dict, out_path: Path) -> None:
    c0, c1, accent, c2 = movie["palette"]
    title = movie["name"].replace("&", "&amp;")
    year = movie["year"]
    genre = movie["genres"][0].upper()
    font_size = 34 if len(title) <= 12 else 26
    svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="320" height="480" viewBox="0 0 320 480">
      <defs>
        <linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stop-color="{c0}"/>
          <stop offset="52%" stop-color="{c1}"/>
          <stop offset="100%" stop-color="{c2}"/>
        </linearGradient>
        <linearGradient id="fade" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="#000000" stop-opacity="0"/>
          <stop offset="65%" stop-color="#000000" stop-opacity="0.18"/>
          <stop offset="100%" stop-color="#000000" stop-opacity="0.82"/>
        </linearGradient>
      </defs>
      <rect width="320" height="480" fill="url(#g)"/>
      {motif_svg(movie["motif"], 320, 480, accent, c1)}
      <rect width="320" height="480" fill="url(#fade)"/>
      <text x="24" y="42" fill="{accent}" font-family="Helvetica Neue, Helvetica, Arial, sans-serif" font-size="11" font-weight="700" letter-spacing="2.2">{genre}</text>
      <text x="24" y="416" fill="#ffffff" font-family="Helvetica Neue, Helvetica, Arial, sans-serif" font-size="{font_size}" font-weight="700" letter-spacing="-0.8">{title}</text>
      <text x="24" y="446" fill="#ffffff" fill-opacity="0.7" font-family="Helvetica Neue, Helvetica, Arial, sans-serif" font-size="14" font-weight="500">{year} · {movie["runtime_min"]} min</text>
    </svg>"""
    render_svg_to_png(svg, out_path, 320, 480)


def render_backdrop(movie: dict, out_path: Path) -> None:
    c0, c1, accent, c2 = movie["palette"]
    svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900" viewBox="0 0 1600 900">
      <defs>
        <linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stop-color="{c0}"/>
          <stop offset="48%" stop-color="{c1}"/>
          <stop offset="100%" stop-color="{c2}"/>
        </linearGradient>
        <radialGradient id="sun" cx="70%" cy="32%" r="48%">
          <stop offset="0%" stop-color="{accent}" stop-opacity="0.38"/>
          <stop offset="100%" stop-color="{accent}" stop-opacity="0"/>
        </radialGradient>
      </defs>
      <rect width="1600" height="900" fill="url(#g)"/>
      <rect width="1600" height="900" fill="url(#sun)"/>
      {motif_svg(movie["motif"], 1600, 900, accent, c1)}
    </svg>"""
    render_svg_to_png(svg, out_path, 1600, 900)


def render_library_art(lib: dict, out_path: Path) -> None:
    c0, c1, accent, c2 = lib["palette"]
    name = lib["name"]
    svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="480" height="270" viewBox="0 0 480 270">
      <defs>
        <linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stop-color="{c0}"/>
          <stop offset="55%" stop-color="{c1}"/>
          <stop offset="100%" stop-color="{c2}"/>
        </linearGradient>
      </defs>
      <rect width="480" height="270" fill="url(#g)"/>
      <circle cx="380" cy="70" r="110" fill="{accent}" fill-opacity="0.22"/>
      <text x="32" y="226" fill="#ffffff" font-family="Helvetica Neue, Helvetica, Arial, sans-serif" font-size="30" font-weight="700" letter-spacing="-0.6">{name}</text>
    </svg>"""
    render_svg_to_png(svg, out_path, 480, 270)


def render_person(name: str, bg: str, fg: str, out_path: Path) -> None:
    initials = "".join(part[0] for part in name.split()[:2]).upper()
    svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="240" height="320" viewBox="0 0 240 320">
      <defs>
        <linearGradient id="g" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="{bg}"/>
          <stop offset="100%" stop-color="#121420"/>
        </linearGradient>
      </defs>
      <rect width="240" height="320" fill="url(#g)"/>
      <circle cx="120" cy="126" r="46" fill="{fg}" fill-opacity="0.24"/>
      <path d="M54 270 C54 214 84 188 120 188 C156 188 186 214 186 270 Z" fill="{fg}" fill-opacity="0.2"/>
      <text x="120" y="140" text-anchor="middle" fill="{fg}" font-family="Helvetica Neue, Helvetica, Arial, sans-serif" font-size="34" font-weight="700">{initials}</text>
    </svg>"""
    render_svg_to_png(svg, out_path, 240, 320)


def movie_to_base_item(movie: dict, full: bool = False) -> dict:
    runtime_ticks = movie["runtime_min"] * 60 * 10_000_000
    pos_ticks = int(movie["position_secs"] * 10_000_000)
    item: dict = {
        "Id": movie["id"],
        "ServerId": SERVER_ID,
        "Name": movie["name"],
        "Type": "Movie",
        "IsFolder": False,
        "Overview": movie["overview"],
        "ProductionYear": movie["year"],
        "RunTimeTicks": runtime_ticks,
        "MediaType": "Video",
        "Container": "mp4",
        "ImageTags": {"Primary": TAG},
        "BackdropImageTags": [TAG],
        "OfficialRating": movie["official_rating"],
        "CommunityRating": movie["rating"],
        "CriticRating": movie["critic"],
        "Genres": movie["genres"],
        "UserData": {
            "PlaybackPositionTicks": pos_ticks,
            "Played": False,
            "IsFavorite": movie["id"] in ("mov-sintel", "mov-spring"),
        },
    }
    if full:
        item["Taglines"] = [movie["tagline"]]
        item["Studios"] = [{"Name": s, "Id": f"studio-{i}"} for i, s in enumerate(movie["studios"])]
        item["People"] = [
            {
                "Id": pid,
                "Name": pname,
                **({"Role": prole} if prole else {}),
                "Type": pkind,
                "PrimaryImageTag": TAG,
            }
            for (pid, pname, prole, pkind, _, _) in movie["people"]
        ]
        item["MediaSources"] = [
            {
                "Id": f"src-{movie['id']}",
                "Container": "mp4",
                "Size": movie["size_bytes"] or 1_350_000_000,
                "SupportsDirectPlay": True,
                "SupportsDirectStream": True,
                "SupportsTranscoding": True,
                "DefaultAudioStreamIndex": 1,
                "MediaStreams": [
                    {
                        "Index": 0,
                        "Type": "Video",
                        "Codec": "hevc",
                        "Width": 1920,
                        "Height": 1080,
                        "BitRate": 12_400_000,
                        "DisplayTitle": "1080p HEVC SDR",
                        "IsDefault": True,
                    },
                    {
                        "Index": 1,
                        "Type": "Audio",
                        "Codec": "aac",
                        "Language": "eng",
                        "Channels": 6,
                        "DisplayTitle": "English · AAC 5.1",
                        "IsDefault": True,
                    },
                    {
                        "Index": 2,
                        "Type": "Subtitle",
                        "Codec": "subrip",
                        "Language": "eng",
                        "DisplayTitle": "English",
                        "IsTextSubtitleStream": True,
                        "IsDefault": True,
                    },
                ],
            }
        ]
        item["Chapters"] = [
            {"StartPositionTicks": 0, "Name": "Opening"},
            {"StartPositionTicks": int(runtime_ticks * 0.25), "Name": "The Journey"},
            {"StartPositionTicks": int(runtime_ticks * 0.65), "Name": "The Cavern"},
        ]
    return item


def build_mock_server(images_dir: Path) -> tuple[socketserver.TCPServer, int]:
    movies_by_id = {m["id"]: m for m in MOVIES}
    views_items = [
        {
            "Id": lib["id"],
            "ServerId": SERVER_ID,
            "Name": lib["name"],
            "Type": "CollectionFolder",
            "CollectionType": lib["collection_type"],
            "IsFolder": True,
            "ImageTags": {"Primary": TAG},
        }
        for lib in LIBRARIES
    ]

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: object) -> None:
            pass

        def send_json(self, data: object, status: int = 200) -> None:
            body = json.dumps(data).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self) -> None:
            parsed = urllib.parse.urlparse(self.path)
            path = parsed.path
            qs = urllib.parse.parse_qs(parsed.query)

            if path == "/Users/Me":
                self.send_json({
                    "Id": USER_ID,
                    "Name": "Matteo",
                    "Policy": {"EnableContentDownloading": True},
                })
                return

            if path == "/UserViews":
                self.send_json({"Items": views_items, "TotalRecordCount": len(views_items)})
                return

            if path == "/Items/Filters":
                genres = sorted({g for m in MOVIES for g in m["genres"]})
                years = sorted({m["year"] for m in MOVIES}, reverse=True)
                self.send_json({"Genres": genres, "Years": years})
                return

            if path == "/Items":
                ids = qs.get("ids")
                if ids:
                    wanted = set(ids[0].split(","))
                    items = [movie_to_base_item(m) for m in MOVIES if m["id"] in wanted]
                else:
                    items = [movie_to_base_item(m) for m in MOVIES]
                self.send_json({"Items": items, "TotalRecordCount": len(items)})
                return

            if path == "/UserItems/Resume":
                # Started and not finished, in catalog order (the most recently played first).
                started = [movie_to_base_item(m) for m in MOVIES if m["position_secs"] > 0]
                self.send_json({"Items": started, "TotalRecordCount": len(started)})
                return

            if path.startswith("/Items/") and path.endswith("/Similar"):
                item_id = path.split("/")[2]
                others = [movie_to_base_item(m) for m in MOVIES if m["id"] != item_id][:6]
                self.send_json({"Items": others, "TotalRecordCount": len(others)})
                return

            if path.startswith("/MediaSegments/"):
                self.send_json({"Items": []})
                return

            if path.startswith("/Items/") and "/Images/" in path:
                parts = path.split("/")
                item_id = parts[2]
                kind = parts[4]
                stem = f"{item_id}-backdrop-{TAG}.img" if kind == "Backdrop" else f"{item_id}-{TAG}.img"
                img = images_dir / stem
                if img.is_file():
                    data = img.read_bytes()
                    self.send_response(200)
                    self.send_header("Content-Type", "image/png")
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                    return
                self.send_response(404)
                self.end_headers()
                return

            if path.startswith("/Items/"):
                item_id = path.split("/")[2]
                if item_id in movies_by_id:
                    self.send_json(movie_to_base_item(movies_by_id[item_id], full=True))
                    return
                self.send_response(404)
                self.end_headers()
                return

            self.send_response(404)
            self.end_headers()

    class ReusableTCPServer(socketserver.ThreadingTCPServer):
        allow_reuse_address = True
        daemon_threads = True

    server = ReusableTCPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


def seed_data_dir(data_dir: Path, server_url: str) -> None:
    images_dir = data_dir / "images"
    media_dir = data_dir / "media"
    images_dir.mkdir(parents=True, exist_ok=True)
    media_dir.mkdir(parents=True, exist_ok=True)

    # Render all library, movie, backdrop, and cast images directly into Jellocal's artwork cache.
    for lib in LIBRARIES:
        render_library_art(lib, images_dir / f"{lib['id']}-{TAG}.img")
    for movie in MOVIES:
        render_poster(movie, images_dir / f"{movie['id']}-{TAG}.img")
        render_backdrop(movie, images_dir / f"{movie['id']}-backdrop-{TAG}.img")
        for pid, pname, _, _, bg, fg in movie["people"]:
            render_person(pname, bg, fg, images_dir / f"{pid}-{TAG}.img")

    db_path = data_dir / "jellocal.db"
    conn = sqlite3.connect(db_path)
    conn.executescript((REPO_ROOT / "migrations" / "0001_init.sql").read_text())
    conn.executescript((REPO_ROOT / "migrations" / "0002_library_views.sql").read_text())
    conn.execute("PRAGMA user_version = 2")

    conn.execute(
        "INSERT INTO servers (id, url, name) VALUES (?, ?, ?)",
        (SERVER_ID, server_url, "Home Cinema"),
    )
    conn.execute(
        "INSERT INTO accounts (server_id, user_id, user_name, can_download, token_fallback, last_used_at) "
        "VALUES (?, ?, ?, 1, ?, ?)",
        (SERVER_ID, USER_ID, "Matteo", "demo-token", int(time.time())),
    )
    conn.execute(
        "INSERT INTO app_state (id, device_id, active_server, settings) VALUES (1, ?, ?, '{}')",
        ("jellocal-screenshot-device", SERVER_ID),
    )

    now = int(time.time())
    for idx, movie in enumerate(MOVIES):
        if not movie["downloaded"]:
            continue
        file_name = f"{SERVER_ID}_{movie['id']}.mp4"
        (media_dir / file_name).write_bytes(b"")
        conn.execute(
            "INSERT INTO downloads "
            "(server_id, item_id, item, file, dir, size, image, quality, audio, subtitles, segments, "
            " completed_at, position, played, position_at, pending_sync) "
            "VALUES (?, ?, ?, ?, NULL, ?, ?, ?, NULL, '[]', '[]', ?, ?, 0, ?, 0)",
            (
                SERVER_ID,
                movie["id"],
                json.dumps(movie_to_base_item(movie, full=True)),
                file_name,
                movie["size_bytes"],
                f"{movie['id']}-{TAG}.img",
                movie["quality"],
                now - idx * 3600,
                movie["position_secs"],
                now - idx * 1800,
            ),
        )

    conn.commit()
    conn.close()


def run_snap(
    binary: Path,
    data_dir: Path,
    out_png: Path,
    theme: str,
    script: list[dict] | None,
    at: str,
    size: str = "1160x740",
    scale: str = "2",
) -> None:
    env = os.environ.copy()
    env["JELLOCAL_DATA_DIR"] = str(data_dir)
    cmd = [
        str(binary),
        "--realtime",
        "--snap",
        str(out_png),
        "--theme",
        theme,
        "--size",
        size,
        "--scale",
        scale,
        "--at",
        at,
    ]
    script_file: Path | None = None
    if script is not None:
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
            json.dump(script, f)
            script_file = Path(f.name)
        cmd.extend(["--script", str(script_file)])
    try:
        res = subprocess.run(cmd, env=env, capture_output=True, text=True)
        if res.returncode != 0:
            print(res.stdout, file=sys.stderr)
            print(res.stderr, file=sys.stderr)
            raise RuntimeError(f"jellocal --snap failed for {out_png.name}")
    finally:
        if script_file is not None:
            script_file.unlink(missing_ok=True)


def main() -> None:
    binary = REPO_ROOT / "target" / "debug" / "jellocal"
    if not binary.is_file():
        print("Building jellocal debug binary...", flush=True)
        subprocess.run(["cargo", "build", "--locked"], cwd=REPO_ROOT, check=True)

    OUT_DIR.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="jellocal-snap-") as tmp:
        data_dir = Path(tmp)
        server, port = build_mock_server(data_dir / "images")
        seed_data_dir(data_dir, f"http://127.0.0.1:{port}")

        try:
            # 1. Movies library view (tap Movies card from Home)
            library_script = [
                {"t": 0.45, "type": "tap", "key": f"card/{SERVER_ID}_lib-movies"},
            ]
            # 2. Movie detail view (Home -> Movies -> Sintel)
            detail_script = [
                {"t": 0.45, "type": "tap", "key": f"card/{SERVER_ID}_lib-movies"},
                {"t": 1.0, "type": "tap", "key": f"card/{SERVER_ID}_mov-sintel"},
            ]

            for theme in ("dark",):  # the site letterboxes the dark app in both themes
                print(f"Capturing library ({theme})...", flush=True)
                run_snap(binary, data_dir, OUT_DIR / f"library-{theme}.png", theme, library_script, at="1.1")
                print(f"Capturing detail ({theme})...", flush=True)
                run_snap(binary, data_dir, OUT_DIR / f"detail-{theme}.png", theme, detail_script, at="1.6")
        finally:
            server.shutdown()
            server.server_close()

        # 3. Offline / Downloads view (server is now shut down, so Jellocal genuinely detects offline)
        offline_script = [
            {"t": 0.6, "type": "tap", "key": "downloads"},
        ]
        for theme in ("dark",):  # the site letterboxes the dark app in both themes
            print(f"Capturing offline ({theme})...", flush=True)
            run_snap(binary, data_dir, OUT_DIR / f"offline-{theme}.png", theme, offline_script, at="1.2")

    # Convert PNGs to high-quality WebP for fast LCP on the web: the @2x capture for wide, dense
    # screens, and a 1160px-wide copy that phones and 1x displays pick from the srcset.
    for png in sorted(OUT_DIR.glob("*.png")):
        webp = png.with_suffix(".webp")
        subprocess.run(
            ["cwebp", "-quiet", "-q", "90", str(png), "-o", str(webp)],
            check=True,
        )
        subprocess.run(
            ["cwebp", "-quiet", "-q", "85", "-resize", "1160", "0", str(png), "-o",
             str(png.with_name(f"{png.stem}-1160.webp"))],
            check=True,
        )
        png.unlink()

    for p in sorted(OUT_DIR.glob("*.webp")):
        print(f"  {p.relative_to(REPO_ROOT)} ({p.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
