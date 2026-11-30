"""Filtrage du raisonnement, découpage et mot d'éveil."""

from __future__ import annotations

import re
import unicodedata

THOUGHT_OPEN = "<|channel>thought"
THOUGHT_CLOSE = "<channel|>"

ABBREVIATIONS = {
    "m",
    "mm",
    "mme",
    "mlle",
    "dr",
    "pr",
    "st",
    "ste",
    "etc",
    "ex",
    "cf",
    "env",
    "av",
    "apr",
    "no",
    "fig",
    "vol",
    "chap",
    "p",
    "pp",
}
TERMINALS = ".!?…"
CLOSERS = "\"»”’)]}"
SOFT_BREAKS = " :;,"


def normalize_text(text: str) -> str:
    """Minuscules, sans accents ni ponctuation, espaces normalisés."""
    decomposed = unicodedata.normalize("NFD", text.lower())
    letters = "".join(
        character
        for character in decomposed
        if unicodedata.category(character) != "Mn"
    )
    return " ".join(re.sub(r"[^a-z0-9]+", " ", letters).split())


def wake_phrases(value: str | None) -> list[str]:
    """Liste de variantes du mot d'éveil, sans espaces internes."""
    parts = re.split(r"[,;\n]+", value or "")
    phrases: list[str] = []
    for part in parts:
        normalized = normalize_text(part).replace(" ", "")
        if not normalized:
            continue
        phrases.append(normalized)
        if normalized.endswith("ss"):
            phrases.append(normalized[:-1])
    return phrases or ["orbis", "orbiss"]


def _distance(left: str, right: str) -> int:
    """Distance de Levenshtein bornée aux petites différences."""
    if left == right:
        return 0
    if abs(len(left) - len(right)) > 2:
        return 3
    previous = list(range(len(right) + 1))
    for row, left_char in enumerate(left, 1):
        current = [row]
        for column, right_char in enumerate(right, 1):
            current.append(
                min(
                    previous[column] + 1,
                    current[column - 1] + 1,
                    previous[column - 1] + (left_char != right_char),
                )
            )
        previous = current
    return previous[-1]


def detect_wake(text: str, phrases: list[str]) -> tuple[bool, str]:
    """Repère le mot d'éveil et renvoie le reste de la phrase d'origine."""
    matches = list(re.finditer(r"[^\W_]+", text, re.UNICODE))
    if not matches:
        return False, ""
    tokens = [normalize_text(match.group(0)) for match in matches]
    best: tuple[tuple[int, int, int], int] | None = None
    for start in range(min(3, len(tokens))):
        for size in range(1, min(3, len(tokens) - start) + 1):
            candidate = "".join(tokens[start : start + size])
            for phrase in phrases:
                threshold = 2 if len(phrase) >= 5 else 1 if len(phrase) == 4 else 0
                distance = _distance(candidate, phrase)
                if distance > threshold:
                    continue
                score = (distance, -size, start)
                if best is None or score < best[0]:
                    best = (score, start + size)
    if best is None:
        return False, ""
    end = best[1]
    remainder = text[matches[end - 1].end() :].lstrip(" \t\n\r,;:!?.…-«»\"'")
    return True, remainder.strip()


def strip_wake(text: str, phrase: str | None) -> tuple[bool, str]:
    """Retire la phrase d'éveil complète, puis retombe sur ses fragments.

    Le détecteur acoustique valide déjà le mot d'éveil. Cette fonction sert
    uniquement à nettoyer la transcription Apple : « Orbis, réveille-toi,
    quelle heure est-il ? » doit devenir « quelle heure est-il ? ».
    """
    parts = wake_phrases(phrase)
    full = normalize_text(phrase or "").replace(" ", "")
    candidates = ([full] if full else []) + parts
    matched, remainder = detect_wake(text, candidates)
    if matched:
        return True, remainder
    tokens = [normalize_text(token) for token in re.findall(r"[^\W_]+", text, re.UNICODE)]
    wake_tokens = {
        normalize_text(token)
        for token in re.findall(r"[^\W_]+", phrase or "", re.UNICODE)
    }
    if tokens and wake_tokens and set(tokens) <= wake_tokens:
        return True, ""
    return False, text


def _prefix_len(value: str, marker: str) -> int:
    """Longueur du plus long suffixe de value qui préfixe marker."""
    limit = min(len(value), len(marker) - 1)
    for size in range(limit, 0, -1):
        if value.endswith(marker[:size]):
            return size
    return 0


class ReasoningFilter:
    """Retire le canal thought de Gemma, y compris entre deux chunks."""

    def __init__(self) -> None:
        self._buffer = ""
        self._in_thought = False

    @property
    def in_thought(self) -> bool:
        return self._in_thought

    def feed(self, text: str) -> str:
        if not text:
            return ""
        self._buffer += text
        output: list[str] = []

        while True:
            if self._in_thought:
                index = self._buffer.find(THOUGHT_CLOSE)
                if index == -1:
                    keep = _prefix_len(self._buffer, THOUGHT_CLOSE)
                    self._buffer = self._buffer[-keep:] if keep else ""
                    break
                self._buffer = self._buffer[index + len(THOUGHT_CLOSE) :]
                self._in_thought = False
                continue

            index = self._buffer.find(THOUGHT_OPEN)
            if index == -1:
                keep = _prefix_len(self._buffer, THOUGHT_OPEN)
                if keep:
                    output.append(self._buffer[:-keep])
                    self._buffer = self._buffer[-keep:]
                else:
                    output.append(self._buffer)
                    self._buffer = ""
                break

            output.append(self._buffer[:index])
            self._buffer = self._buffer[index + len(THOUGHT_OPEN) :]
            self._in_thought = True

        return "".join(output)

    def flush(self) -> str:
        if self._in_thought:
            self._buffer = ""
            return ""
        output, self._buffer = self._buffer, ""
        return output


class SentenceChunker:
    """Isole des phrases complètes pour la synthèse vocale."""

    def __init__(self, min_chars: int = 12, max_chars: int = 220) -> None:
        self.min_chars = min_chars
        self.max_chars = max_chars
        self._buffer = ""

    def _is_abbreviation(self, position: int) -> bool:
        start = position - 1
        while start >= 0 and not self._buffer[start].isspace():
            start -= 1
        word = self._buffer[start + 1 : position].strip("«»\"'()[]").lower()
        if not word:
            return False
        if word in ABBREVIATIONS:
            return True
        return len(word) == 1 and word.isalpha()

    def _next_sentence(self) -> str | None:
        for index, character in enumerate(self._buffer):
            if character == "\n":
                candidate = self._buffer[:index].strip()
                if len(candidate) >= self.min_chars:
                    self._buffer = self._buffer[index + 1 :].lstrip()
                    return candidate
                continue

            if character not in TERMINALS:
                continue

            end = index + 1
            while end < len(self._buffer) and self._buffer[end] in CLOSERS:
                end += 1
            if end >= len(self._buffer):
                return None
            if not self._buffer[end].isspace():
                continue
            if character == "." and self._is_abbreviation(index):
                continue

            candidate = self._buffer[:end].strip()
            if len(candidate) < self.min_chars:
                continue
            self._buffer = self._buffer[end:].lstrip()
            return candidate

        if len(self._buffer) > self.max_chars:
            window = self._buffer[: self.max_chars]
            cut = max(window.rfind(mark) for mark in SOFT_BREAKS)
            if cut < self.min_chars:
                cut = window.rfind(" ")
            if cut < self.min_chars:
                cut = self.max_chars
            else:
                cut += 1
            candidate = self._buffer[:cut].strip()
            self._buffer = self._buffer[cut:].lstrip()
            if candidate:
                return candidate
        return None

    def feed(self, text: str) -> list[str]:
        self._buffer += text
        sentences: list[str] = []
        while True:
            sentence = self._next_sentence()
            if sentence is None:
                break
            sentences.append(sentence)
        return sentences

    def flush(self) -> str | None:
        remaining = self._buffer.strip()
        self._buffer = ""
        return remaining or None
