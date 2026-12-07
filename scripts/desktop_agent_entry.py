"""PyInstaller entry point; the same main also supports python -m."""
from g2a_core.desktop_agent import main

if __name__ == "__main__":
    raise SystemExit(main())
