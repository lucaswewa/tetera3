"""A module that never finishes importing, for P2.11b's tests of the time to start."""

import threading

threading.Event().wait()
