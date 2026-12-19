"""Which model a benchmark ran on, for results.

A cloud model's name can start meaning a newer version without notice
(deepseek-v4.1-flash:cloud moves from version 1017 to 1214 on 2027-01-07), so
each run records what Ollama said about the model: the version it stands for
and the date of that version. Stdlib only."""
import json, urllib.request

OLLAMA = "http://localhost:11434"


def describe(model, provider="ollama"):
    """What Ollama says about `model`: name, provider, parent_model (e.g.
    "deepseek-v4.1-flash:1017") and modified_at (the version's date). For
    another provider, or when Ollama doesn't answer, only name and provider."""
    info = {"name": model, "provider": provider}
    if provider != "ollama":
        return info
    try:
        request = urllib.request.Request(f"{OLLAMA}/api/show", data=json.dumps({"model": model}).encode(),
                                         headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=10) as reply:
            shown = json.load(reply)
    except (OSError, ValueError):
        return info
    info["parent_model"] = shown.get("details", {}).get("parent_model", "")
    info["modified_at"] = shown.get("modified_at", "")
    return info


def line(info):
    """One line for the console: "model: deepseek-v4.1-flash:cloud (deepseek-v4.1-flash, 2026-10-17)"."""
    extra = ", ".join(x for x in (info.get("parent_model"), info.get("modified_at", "")[:10]) if x)
    return f"model: {info['name']}" + (f" ({extra})" if extra else "")
