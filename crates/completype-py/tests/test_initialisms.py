from completype import Index, MatchKind


DOCS = [
    {"id": 1, "text": "International Business Machines", "popularity": 0.5},
    {"id": 2, "text": "United States of America", "popularity": 0.5},
]


def test_initialisms_match_when_built():
    assert Index.from_documents(DOCS).complete("ibm") == []
    index = Index.from_documents(DOCS, initialisms=True)
    hit = index.complete("ibm")[0]
    assert (hit.id, hit.kind) == (1, MatchKind.INITIALISM)
    assert index.complete("U.S.A.")[0].id == 2
