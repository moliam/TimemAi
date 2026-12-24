"""Offline contract checks for the shipped Kivy (chj.cloud llm-gateway) template.

Mirrors validate_deepseek_model_catalog.py, but the template is configuration,
not bundled code: it ships under docs/examples/catalog (evidence snapshot beside it in
catalog-sources/, because the loader directory may contain only model JSON) and
is loaded through TIMEM_MODEL_CATALOG_DIR. Only the provider and the reasoning adapter live in
the binary; this file must match the documented wire and the live-probed
limits recorded in the sources snapshot.
"""
import copy
import json
from pathlib import Path
from urllib.parse import urlparse
from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]
MODEL_ID = "kivy-deepseek-v4_1-flash-1214"
BASE_URL = "http://llm-gateway-proxy.inner.chj.cloud/llm-gateway/v1"


def validate(catalog, sources):
    schema = json.loads((ROOT / "resources/provider_model_catalog.schema.json").read_text())
    Draft202012Validator(schema).validate(catalog)
    assert len(catalog["models"]) == 1
    m = catalog["models"][0]
    assert m["id"] == "kivy-deepseek-v4-1-flash-1214"
    assert m["model_id"] == MODEL_ID and m["provider_id"] == "openai"
    assert m["connection"]["default_base_url"] == BASE_URL
    assert m["connection"]["auth_handler"] == "bearer_api_key"
    dimensions = {d["id"]: d for d in m["dimensions"]}
    assert [o["id"] for o in dimensions["reasoning.effort"]["options"]] == ["none", "low", "high", "max"]
    assert dimensions["reasoning.effort"]["default_policy"]["official_value"] == "high"
    assert [o["id"] for o in dimensions["api.protocol"]["options"]] == ["openai-compatible"]
    assert [p["protocol"] for p in m["profiles"]] == ["openai-compatible"]
    p = m["profiles"][0]
    assert p["route"] == "/chat/completions"
    assert p["function_calling"] == "supported"
    # The gateway documents tool_choice `required` only as a schema value, not
    # as a supported level for this model; keep the conservative declaration.
    assert p["required_tool_choice"] is False
    assert p["binding_status"] == "api_reference_reviewed"
    assert p["bindings"] == [
        {"dimension": "reasoning.effort", "handler": "enum_body_field", "path": "/reasoning_effort"}
    ]
    # Live-probed: 1.3M input -> 400 "Range of input length should be [1, 1048576]";
    # max_tokens 384001 -> 503, 384000 -> 200.
    assert m["limits"]["context_window_tokens"] == 1048576
    # Product requirement: this endpoint's default context length is 28K. It is
    # carried as the documented input cap so the template suggestion and the UI
    # ceiling both start at 28000 while the hard window stays at the probed 1M.
    assert m["limits"]["max_input_tokens"] == 28000
    assert m["limits"]["max_output_tokens"] == 384000

    def check_refs(value):
        if isinstance(value, dict):
            for key, child in value.items():
                if key == "source_refs":
                    assert child and all(ref in sources["sources"] for ref in child)
                else:
                    check_refs(child)
        elif isinstance(value, list):
            for child in value:
                check_refs(child)

    check_refs(catalog)
    for source in sources["sources"].values():
        assert urlparse(source["url"]).hostname == "llm-gateway-proxy.inner.chj.cloud"
        assert len(source["sha256"]) == 64
        assert all(c in "0123456789abcdef" for c in source["sha256"])
    excerpt = sources["sources"]["kivy-gateway-kivy-deepseek-v4_1-flash-1214-doc"]["excerpt"]
    assert "1048576" in excerpt and "384000" in excerpt and "reasoning_effort" in excerpt


if __name__ == "__main__":
    catalog = json.loads((ROOT / "docs/examples/catalog/kivy_model_catalog.json").read_text())
    sources = json.loads((ROOT / "docs/examples/catalog-sources/kivy_model_catalog.sources.json").read_text())
    validate(catalog, sources)
    for mutate in (
        lambda c: c["models"][0].__setitem__("provider_id", "deepseek"),
        lambda c: c["models"][0]["profiles"][0].__setitem__("required_tool_choice", True),
        lambda c: c["models"][0]["limits"].__setitem__("max_output_tokens", 393216),
        lambda c: c["models"][0]["limits"].__setitem__("max_input_tokens", None),
    ):
        invalid = copy.deepcopy(catalog)
        mutate(invalid)
        try:
            validate(invalid, sources)
        except (AssertionError, ValueError):
            continue
        raise SystemExit("negative case unexpectedly passed")
    print("kivy catalog contract ok")
