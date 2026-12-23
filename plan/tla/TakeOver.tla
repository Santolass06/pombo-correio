---- MODULE TakeOver ----
EXTENDS Naturals

CONSTANTS Days, Asks

VARIABLES admin, asked, stopped, age, suspended

vars == <<admin, asked, stopped, age, suspended>>

Devices == {"admin", "substitute", "member"}
Others == Devices \ {"admin"}
Requests == 1..Asks

TypeOK ==
  /\ admin \in {"here", "gone", "stolen"}
  /\ asked \in [Devices -> SUBSET Requests]
  /\ stopped \in [Devices -> SUBSET Requests]
  /\ age \in [Devices -> [Requests -> 0..Days]]
  /\ suspended \in [Devices -> BOOLEAN]

Init ==
  /\ admin = "here"
  /\ asked = [d \in Devices |-> {}]
  /\ stopped = [d \in Devices |-> {}]
  /\ age = [d \in Devices |-> [n \in Requests |-> 0]]
  /\ suspended = [d \in Devices |-> FALSE]

LeadsBy(d, n) == n \in asked[d] \ stopped[d] /\ age[d][n] = Days
Leads(d) == \E n \in Requests : LeadsBy(d, n)

AdminIsGone ==
  /\ admin = "here" /\ admin' = "gone"
  /\ UNCHANGED <<asked, stopped, age, suspended>>

AdminIsStolen ==
  /\ admin = "here" /\ admin' = "stolen"
  /\ UNCHANGED <<asked, stopped, age, suspended>>

MemberSuspends ==
  /\ admin = "stolen" /\ ~suspended["member"]
  /\ suspended' = [suspended EXCEPT !["member"] = TRUE]
  /\ UNCHANGED <<admin, asked, stopped, age>>

SubstituteAsks ==
  /\ asked["substitute"] \subseteq stopped["substitute"]
  /\ \E n \in Requests :
       /\ n \notin asked["substitute"]
       /\ \A m \in Requests : m < n => m \in asked["substitute"]
       /\ asked' = [asked EXCEPT !["substitute"] = @ \cup {n}]
  /\ UNCHANGED <<admin, stopped, age, suspended>>

AdminStops ==
  /\ admin /= "gone" /\ ~suspended["admin"]
  /\ asked["admin"] \ stopped["admin"] /= {}
  /\ stopped' = [stopped EXCEPT !["admin"] = asked["admin"]]
  /\ UNCHANGED <<admin, asked, age, suspended>>

DayPasses ==
  /\ \E d \in Devices : \E n \in asked[d] : age[d][n] < Days
  /\ age' = [d \in Devices |-> [n \in Requests |->
               IF n \in asked[d] /\ age[d][n] < Days THEN age[d][n] + 1 ELSE age[d][n]]]
  /\ UNCHANGED <<admin, asked, stopped, suspended>>

TakesFrom(to, from) == ~(from = "admin" /\ suspended[to])

ListGoes(from, to) ==
  /\ from /= to
  /\ admin = "gone" => "admin" \notin {from, to}
  /\ TakesFrom(to, from)
  /\ asked' = [asked EXCEPT ![to] = @ \cup asked[from]]
  /\ stopped' = [stopped EXCEPT ![to] = @ \cup stopped[from]]
  /\ suspended' = [suspended EXCEPT ![to] = @ \/ suspended[from]]
  /\ UNCHANGED <<admin, age>>

Next ==
  \/ AdminIsGone \/ AdminIsStolen \/ MemberSuspends
  \/ SubstituteAsks \/ AdminStops \/ DayPasses
  \/ \E from, to \in Devices : ListGoes(from, to)

Progress ==
  /\ WF_vars(DayPasses)
  /\ WF_vars(admin = "here" /\ AdminStops)
  /\ \A from, to \in Devices : WF_vars(ListGoes(from, to))

Spec == Init /\ [][Next]_vars /\ Progress

NobodyLeadsBeforeTheDays ==
  \A d \in Devices, n \in Requests : LeadsBy(d, n) => n \in asked["substitute"] /\ age[d][n] = Days

StoppedMeansNotLeading ==
  \A d \in Devices, n \in Requests : n \in stopped[d] => ~LeadsBy(d, n)

OnlyWhatWasAskedIsStopped == \A d \in Devices : stopped[d] \subseteq asked[d]

LeadingStartsOnlyAfterTheDays ==
  [][\A d \in Devices, n \in Requests :
       LeadsBy(d, n)' /\ ~LeadsBy(d, n) => n \in asked[d] /\ age[d][n] = Days - 1]_vars

AnAdminWhoIsHereKeepsTheFamily ==
  [](admin = "here") => \A n \in Requests : (n \in asked["substitute"]) ~> [](\A d \in Devices : ~LeadsBy(d, n))

WithTheAdminGoneTheSubstituteLeads ==
  \A n \in Requests :
    (admin = "gone" /\ n \in asked["substitute"] /\ \A d \in Others : n \notin stopped[d])
      ~> \A d \in Others : LeadsBy(d, n)

ASuspendedAdminStopsNothing ==
  \A n \in Requests :
    ((\A d \in Others : suspended[d]) /\ n \in asked["substitute"] /\ \A d \in Others : n \notin stopped[d])
      ~> \A d \in Others : LeadsBy(d, n)

AllAgree == \A d, e \in Others : Leads(d) = Leads(e)
====
