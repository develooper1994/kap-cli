"""The Python API is part of the public interface (see README, "Kararlılık").

``test_api_matches_snapshot`` fails when a public name or a parameter changes so that every
change is deliberate: adding is fine (MINOR), renaming or removing breaks callers (MAJOR).
Note it in CHANGELOG.md and refresh the snapshot with
``UPDATE_SNAPSHOTS=1 python -m pytest crates/py/tests/test_api_surface.py``.
``test_stub_matches_runtime`` keeps the type stub (_kapetl.pyi) in step with the module.
"""

import ast
import inspect
import os
from pathlib import Path

import kapetl

HERE = Path(__file__).parent
SNAPSHOT = HERE / "snapshots" / "api.txt"
STUB = HERE.parent / "python" / "kapetl" / "_kapetl.pyi"


def _text_signature(obj):
    # inspect cannot read some native signatures (CPython fails on non-ASCII defaults such as
    # "tümü"), so read the text pyo3 generates; "$self" marks the bound argument.
    text = getattr(obj, "__text_signature__", None)
    return text.replace("$self", "self, /") if text else None


def _signature(obj):
    # prefer the generated text: its formatting does not depend on the Python version
    text = _text_signature(obj)
    if text:
        return text
    try:
        return str(inspect.signature(obj))
    except (TypeError, ValueError):
        return "(...)"


def _public(cls):
    return sorted(n for n in vars(cls) if not n.startswith("_") or n == "__init__")


def api_dump():
    lines = []
    for name in sorted(kapetl.__all__):
        obj = getattr(kapetl, name)
        if inspect.isclass(obj) and issubclass(obj, BaseException):
            bases = ", ".join(b.__name__ for b in obj.__bases__)
            lines.append(f"exception {name}({bases})")
        elif inspect.isclass(obj):
            lines.append(f"class {name}{_signature(obj)}")
            for member in _public(obj):
                attr = inspect.getattr_static(obj, member)
                if isinstance(attr, property) or type(attr).__name__ == "getset_descriptor":
                    lines.append(f"  property {member}")
                elif member != "__init__":
                    lines.append(f"  def {member}{_signature(getattr(obj, member))}")
        elif callable(obj):
            lines.append(f"def {name}{_signature(obj)}")
        else:
            lines.append(f"{name}: {type(obj).__name__}")
    return "\n".join(lines) + "\n"


def test_api_matches_snapshot():
    actual = api_dump()
    if os.environ.get("UPDATE_SNAPSHOTS"):
        SNAPSHOT.write_text(actual, encoding="utf-8")
        return
    expected = SNAPSHOT.read_text(encoding="utf-8").replace("\r\n", "\n")
    # Before Python 3.10, native classes of an abi3 module do not expose their constructor
    # signature; compare that line only where it can be read (the newer Pythons in CI do).
    unreadable = {line for line in actual.splitlines() if line.startswith("class ") and line.endswith("(...)")}
    expected = "\n".join(
        f"{line.split('(')[0]}(...)" if f"{line.split('(')[0]}(...)" in unreadable else line
        for line in expected.splitlines()
    ) + "\n"
    assert actual == expected, (
        "the Python API changed. If this is intended, note it in CHANGELOG.md (removing or "
        "renaming is a breaking change) and run "
        "UPDATE_SNAPSHOTS=1 python -m pytest crates/py/tests/test_api_surface.py"
    )


def _stub_params(fn):
    a = fn.args
    return [p.arg for p in a.posonlyargs + a.args + a.kwonlyargs if p.arg != "self"]


def _runtime_params(obj):
    try:
        return [p for p in inspect.signature(obj).parameters if p not in ("self", "$self")]
    except (TypeError, ValueError, UnicodeError):
        text = _text_signature(obj)
        if text is None:
            return None
        return _stub_params(ast.parse(f"def f{text}: pass").body[0])


def test_stub_matches_runtime():
    tree = ast.parse(STUB.read_text(encoding="utf-8"))
    for node in tree.body:
        if isinstance(node, ast.FunctionDef):
            runtime = _runtime_params(getattr(kapetl._kapetl, node.name))
            if runtime is not None:
                assert runtime == _stub_params(node), node.name
        elif isinstance(node, ast.ClassDef):
            cls = getattr(kapetl._kapetl, node.name)
            for fn in node.body:
                if not isinstance(fn, ast.FunctionDef) or fn.name == "__init__":
                    continue
                assert hasattr(cls, fn.name), f"{node.name}.{fn.name} is in the stub only"
                if any(isinstance(d, ast.Name) and d.id == "property" for d in fn.decorator_list):
                    continue
                runtime = _runtime_params(getattr(cls, fn.name))
                if runtime is not None:
                    assert runtime == _stub_params(fn), f"{node.name}.{fn.name}"
            stub_methods = {f.name for f in node.body if isinstance(f, ast.FunctionDef)}
            missing = [m for m in _public(cls) if m != "__init__" and m not in stub_methods]
            assert not missing, f"{node.name}: not in the stub: {missing}"
