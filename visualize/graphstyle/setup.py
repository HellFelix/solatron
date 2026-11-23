"""python -m graphstyle.setup: download kaleido's Chrome into visualize/chrome.

Run from visualize/: cd visualize && uv run python -m graphstyle.setup"""

import kaleido

from graphstyle.output import CHROME_DIR


def main() -> None:
    print(kaleido.get_chrome_sync(path=CHROME_DIR))


if __name__ == "__main__":
    main()
