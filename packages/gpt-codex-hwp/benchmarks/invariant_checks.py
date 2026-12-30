"""Shared Z3 check. Reject vacuous preconditions, unknowns and counterexamples."""
from z3 import Not, Solver, sat, unsat


def prove(name, assumptions, claim, *, emit=True):
    solver = Solver()
    solver.set(timeout=5000)
    solver.add(*assumptions)
    feasible = solver.check()
    if feasible != sat:
        raise AssertionError((name, "precondition", feasible))
    solver.add(Not(claim))
    result = solver.check()
    if result != unsat:
        raise AssertionError((name, result, solver.model() if result == sat else solver.reason_unknown()))
    if emit:
        print("proved", name)
