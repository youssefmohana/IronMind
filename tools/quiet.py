"""Measure only while the computer has nothing else to do. A laptop in use gives any
system a tenth of its speed for seconds at a time.

`quiet(run)` runs a short check on every core before and after, the same for all
systems, and repeats a run that was disturbed. What counts as undisturbed comes from
the best check so far, not from what is being measured."""
import hashlib, os, sys, time
from concurrent.futures import ThreadPoolExecutor

DATA = bytes(1 << 20)
# A hot processor still reaches 0.75 of a cool one here; other programs push it below 0.6.
ENOUGH = 0.7
CORES = os.cpu_count()
best = 0.0


def check():
    """How fast all cores hash together, for about 50 ms."""
    global best
    with ThreadPoolExecutor(CORES) as pool:
        begin = time.perf_counter()
        # Hashing 1 MB lets Python's other threads run meanwhile.
        list(pool.map(lambda _: hashlib.sha256(DATA).digest(), range(4 * CORES)))
        speed = 4 * CORES / (time.perf_counter() - begin)
    best = max(best, speed)
    return speed >= ENOUGH * best


def wait(minutes=10):
    """Until the computer is quiet three times in a row."""
    end, good = time.time() + 60 * minutes, 0
    if not best:
        for _ in range(10):
            check()
            time.sleep(0.2)
    while good < 3:
        good = good + 1 if check() else 0
        if time.time() > end:
            return print(f"     busy for {minutes} minutes, measured all the same", file=sys.stderr, flush=True)
        time.sleep(0.3 if good else 3)


def calm_now():
    """A run leaves the processor hot, the heavier the hotter. That passes within
    seconds, another program does not."""
    for _ in range(4):
        if check():
            return True
        time.sleep(1)
    return False


def quiet(run, tries=4):
    for _ in range(tries):
        wait()
        result = run()
        if calm_now():
            return result
        print("     disturbed, once more", file=sys.stderr, flush=True)
    print("     still disturbed, kept all the same", file=sys.stderr, flush=True)
    return result
