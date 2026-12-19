import pytest

import completype
from completype import Index, MatchKind


DOCS = [
    {"id": 1, "text": "Wireless earbuds", "popularity": 0.5, "synonyms": ["Bluetooth headphones"]},
    {"id": 2, "text": "Bluetooth speaker", "popularity": 0.5},
    {"id": 3, "text": "Mohammed Ali", "popularity": 0.5, "synonyms": ["Cassius Clay"]},
]


def kinds(hits):
    return [(h.id, h.kind) for h in hits]


def test_weighted_synonyms_rank_with_texts():
    index = Index.from_documents(DOCS)
    assert kinds(index.complete("bluetooth")) == [(2, MatchKind.PREFIX)]
    weighted = index.complete("bluetooth", alias_weight=0.5)
    assert kinds(weighted) == [(2, MatchKind.PREFIX), (1, MatchKind.SYNONYM)]


def test_misspelt_synonyms_need_alias_typos():
    assert Index.from_documents(DOCS).complete("casius cla", alias_weight=0.8) == []
    index = Index.from_documents(DOCS, alias_typos=True)
    hits = index.complete("casius cla", alias_weight=0.8)
    assert kinds(hits) == [(3, MatchKind.FUZZY_SYNONYM)]
    assert hits[0].kind == "fuzzy_synonym"


def test_invalid_weights_are_rejected():
    with pytest.raises(completype.InvalidInputError):
        Index.from_documents(DOCS).complete("bluetooth", alias_weight=1.5)


def test_a_client_explains_the_synonym_it_corrected_to():
    names = completype.Client(alias_typos=True).get_or_create_collection("names")
    names.add(DOCS)
    hits = names.complete("casius", alias_weight=0.8, explain=True)
    assert hits[0].id == 3
    assert hits[0].details.matched == "Cassius Clay"
