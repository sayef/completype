import pytest

import completype
from completype import Index


DOCS = [
    {"id": 1, "text": "Café Crème", "popularity": 0.9},
    {"id": 2, "text": "Straße der Pariser Kommune", "popularity": 0.5},
    {"id": 3, "text": "Łódź Fabryczna", "popularity": 0.6, "synonyms": ["Lodz Central"]},
]


def ids(hits):
    return [h.id for h in hits]


def test_accents_fold_when_asked():
    index = Index.from_documents(DOCS, fold="accents")
    assert ids(index.complete("cafe creme")) == [1]
    assert ids(index.complete("lodz")) == [3]
    hit = index.complete("strass")[0]
    start, end = hit.highlights[0]
    assert hit.text[start:end] == "Straß"


def test_accents_matter_by_default():
    index = Index.from_documents(DOCS)
    assert 3 not in ids(index.complete("lodz"))
    assert ids(index.complete("łódź")) == [3]


def test_unknown_fold_is_rejected():
    with pytest.raises(completype.InvalidInputError):
        Index.from_documents(DOCS, fold="nfc")


def test_a_database_folds_what_it_writes(tmp_path):
    db = completype.connect(str(tmp_path), fold="accents")
    txn = db.begin()
    txn.append("places", DOCS)
    txn.commit()
    assert ids(db.engine().complete("cafe", ["places"])) == [1]
