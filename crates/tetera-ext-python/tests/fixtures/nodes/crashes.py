"""A module whose worker ends as it imports it, with exit code 5, for P2.11b's tests."""

import os

os._exit(5)
