from orbis.speech import (
    ReasoningFilter,
    SentenceChunker,
    detect_wake,
    strip_wake,
    wake_phrases,
)


def test_filter_keeps_plain_text() -> None:
    filter_ = ReasoningFilter()
    assert filter_.feed("Bonjour, comment") == "Bonjour, comment"
    assert filter_.feed(" vas-tu ?") == " vas-tu ?"
    assert filter_.flush() == ""


def test_filter_removes_thought_channel() -> None:
    filter_ = ReasoningFilter()
    joined = "".join(
        [
            filter_.feed("<|channel>thou"),
            filter_.feed("ght\nJe réfléchis.\n<channel|>"),
            filter_.feed("Voici la réponse."),
            filter_.flush(),
        ]
    )
    assert joined == "Voici la réponse."


def test_filter_drops_unclosed_thought() -> None:
    filter_ = ReasoningFilter()
    emitted = filter_.feed("<|channel>thought\nraisonnement secret")
    assert emitted == ""
    assert filter_.in_thought
    assert filter_.flush() == ""


def test_filter_handles_marker_prefix_at_end() -> None:
    filter_ = ReasoningFilter()
    first = filter_.feed("Bonjour <|channel")
    second = filter_.feed(">thought\nsecret<channel|> monde")
    assert first == "Bonjour "
    assert (first + second).strip() == "Bonjour  monde".strip()


def test_chunker_splits_sentences() -> None:
    chunker = SentenceChunker(min_chars=5)
    assert chunker.feed("Bonjour tout le monde. Comment vas-tu ?") == [
        "Bonjour tout le monde.",
    ]
    assert chunker.feed(" Je vais bien !") == ["Comment vas-tu ?"]
    assert chunker.flush() == "Je vais bien !"


def test_chunker_protects_abbreviations_and_decimals() -> None:
    chunker = SentenceChunker(min_chars=4)
    sentences = chunker.feed("M. Dupont arrive à 3.5 heures. Il repartira ensuite.")
    assert sentences == ["M. Dupont arrive à 3.5 heures."]
    assert chunker.flush() == "Il repartira ensuite."


def test_chunker_keeps_closing_quotes() -> None:
    chunker = SentenceChunker(min_chars=4)
    assert chunker.feed("Il a dit « bonjour ». Puis il est parti.") == [
        "Il a dit « bonjour »."
    ]


def test_chunker_forces_long_segment() -> None:
    chunker = SentenceChunker(min_chars=5, max_chars=40)
    sentences = chunker.feed("un deux trois quatre cinq six sept huit neuf dix onze douze")
    assert sentences
    assert all(len(sentence) <= 41 for sentence in sentences)
    assert chunker.flush()


def test_wake_phrases_expands_spelling() -> None:
    assert wake_phrases("Orbiss") == ["orbiss", "orbis"]
    assert wake_phrases("Orbiss, Hé Orbis") == [
        "orbiss",
        "orbis",
        "heorbis",
    ]


def test_detect_wake_with_accents_and_punctuation() -> None:
    matched, remainder = detect_wake(
        "Orbiss, quelle heure est-il ?", wake_phrases("Orbiss")
    )
    assert matched
    assert remainder == "quelle heure est-il ?"


def test_detect_wake_accepts_spaced_spelling() -> None:
    matched, remainder = detect_wake("Or bis, mets la musique", ["orbis"])
    assert matched
    assert remainder == "mets la musique"


def test_detect_wake_rejects_unrelated_speech() -> None:
    matched, _ = detect_wake("Quelle heure est-il ?", wake_phrases("Orbiss"))
    assert not matched


def test_detect_wake_alone_has_empty_remainder() -> None:
    matched, remainder = detect_wake("Orbiss.", wake_phrases("Orbiss"))
    assert matched
    assert remainder == ""


def test_detect_wake_tolerates_transcription_variants() -> None:
    for text in ("Hors bis, mets la musique", "Aubis, mets la musique"):
        matched, remainder = detect_wake(text, wake_phrases("Orbiss"))
        assert matched, text
        assert remainder == "mets la musique"


def test_detect_wake_ignores_near_misses() -> None:
    for text in ("Au lit, il fait froid", "Quelle heure est-il ?"):
        matched, _ = detect_wake(text, wake_phrases("Orbiss"))
        assert not matched, text


def test_strip_wake_removes_the_full_local_phrase() -> None:
    matched, remainder = strip_wake(
        "Orbis, réveille-toi, quelle heure est-il ?",
        "Orbis, réveille-toi",
    )
    assert matched
    assert remainder == "quelle heure est-il ?"


def test_strip_wake_treats_a_partial_phrase_as_wake_only() -> None:
    for text in ("Orbis", "réveille-toi", "toi"):
        matched, remainder = strip_wake(text, "Orbis, réveille-toi")
        assert matched, text
        assert remainder == ""


def test_strip_wake_prefers_the_full_phrase_over_a_partial_match() -> None:
    matched, remainder = strip_wake(
        "Orby, réveille-toi, quelle heure est-il ?",
        "Orbis, réveille-toi",
    )
    assert matched
    assert remainder == "quelle heure est-il ?"


def test_strip_wake_accepts_the_name_followed_by_a_command() -> None:
    matched, remainder = strip_wake("Orbis, mets la musique", "Orbis, réveille-toi")
    assert matched
    assert remainder == "mets la musique"


def test_strip_wake_rejects_a_similar_sounding_sentence() -> None:
    matched, remainder = strip_wake("Ouais mais attends", "Orbis, réveille-toi")
    assert not matched
    assert remainder == "Ouais mais attends"


def test_strip_wake_accepts_the_name_alone_and_its_variants() -> None:
    for text in (
        "Orbis",
        "Orbiss",
        "Orbice",
        "Orbisse",
        "Orby",
        "Aubis",
        "Hors bis",
        "Hé, Orbis",
    ):
        matched, remainder = strip_wake(text, "Orbis")
        assert matched, text
        assert remainder == ""


def test_strip_wake_keeps_the_command_after_the_name() -> None:
    matched, remainder = strip_wake("Orbiss, quelle heure est-il ?", "Orbis")
    assert matched
    assert remainder == "quelle heure est-il ?"


def test_strip_wake_still_removes_the_old_suffix() -> None:
    matched, remainder = strip_wake(
        "Orbis, réveille-toi, quelle heure est-il ?", "Orbis"
    )
    assert matched
    assert remainder == "quelle heure est-il ?"


def test_strip_wake_rejects_orbit_words_and_common_speech() -> None:
    for text in (
        "Orbite",
        "Orbital",
        "L'orbite basse",
        "Ouais mais attends",
        "Au lit",
    ):
        matched, remainder = strip_wake(text, "Orbis")
        assert not matched, text
        assert remainder == text
