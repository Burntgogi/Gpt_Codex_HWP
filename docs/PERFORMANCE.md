# Performance checks

Run the integrated verifier from the package directory. style300MiB scans a generated long document. search300MiB performs an initial search, a near-tail UTF-16 range read and a different two-term search on a single connection. Peak working set refers to the native worker. These operations are different workloads and their ratio is not an end-to-end speedup.

For a like-for-like comparison, run python -B benchmarks/stdio-snapshot.py after verification. It requires identical responses for eight fresh connections and eight requests to one connection.
