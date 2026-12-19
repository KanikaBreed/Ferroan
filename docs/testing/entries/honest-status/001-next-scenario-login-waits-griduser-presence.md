`next_scenario_login_waits_for_griduser_and_presence_to_settle` runs the grid
scenario scheduler against controlled HTTP service replies. It first leaves
only GridUser online, then only Presence populated, then holds the final empty
Presence reply. The next scenario's login is attempted only after that reply
is released. The live grid run covers the same boundary against pinned C#.
