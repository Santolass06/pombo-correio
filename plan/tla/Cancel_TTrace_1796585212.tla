---- MODULE Cancel_TTrace_1796585212 ----
EXTENDS Sequences, TLCExt, Cancel, Toolbox, Naturals, TLC

_expression ==
    LET Cancel_TEExpression == INSTANCE Cancel_TEExpression
    IN Cancel_TEExpression!expression
----

_trace ==
    LET Cancel_TETrace == INSTANCE Cancel_TETrace
    IN Cancel_TETrace!trace
----

_inv ==
    ~(
        TLCGet("level") = Len(_TETrace)
        /\
        r = ("received")
        /\
        s = ("cancelled")
        /\
        toR = (TRUE)
        /\
        sCancel = (TRUE)
        /\
        toS = (FALSE)
        /\
        rCancel = (FALSE)
        /\
        written = (3)
        /\
        reply = ("ok")
    )
----

_init ==
    /\ toR = _TETrace[1].toR
    /\ toS = _TETrace[1].toS
    /\ rCancel = _TETrace[1].rCancel
    /\ reply = _TETrace[1].reply
    /\ sCancel = _TETrace[1].sCancel
    /\ r = _TETrace[1].r
    /\ s = _TETrace[1].s
    /\ written = _TETrace[1].written
----

_next ==
    /\ \E i,j \in DOMAIN _TETrace:
        /\ \/ /\ j = i + 1
              /\ i = TLCGet("level")
        /\ toR  = _TETrace[i].toR
        /\ toR' = _TETrace[j].toR
        /\ toS  = _TETrace[i].toS
        /\ toS' = _TETrace[j].toS
        /\ rCancel  = _TETrace[i].rCancel
        /\ rCancel' = _TETrace[j].rCancel
        /\ reply  = _TETrace[i].reply
        /\ reply' = _TETrace[j].reply
        /\ sCancel  = _TETrace[i].sCancel
        /\ sCancel' = _TETrace[j].sCancel
        /\ r  = _TETrace[i].r
        /\ r' = _TETrace[j].r
        /\ s  = _TETrace[i].s
        /\ s' = _TETrace[j].s
        /\ written  = _TETrace[i].written
        /\ written' = _TETrace[j].written

\* Uncomment the ASSUME below to write the states of the error trace
\* to the given file in Json format. Note that you can pass any tuple
\* to `JsonSerialize`. For example, a sub-sequence of _TETrace.
    \* ASSUME
    \*     LET J == INSTANCE Json
    \*         IN J!JsonSerialize("Cancel_TTrace_1796585212.json", _TETrace)

=============================================================================

 Note that you can extract this module `Cancel_TEExpression`
  to a dedicated file to reuse `expression` (the module in the 
  dedicated `Cancel_TEExpression.tla` file takes precedence 
  over the module `Cancel_TEExpression` below).

---- MODULE Cancel_TEExpression ----
EXTENDS Sequences, TLCExt, Cancel, Toolbox, Naturals, TLC

expression == 
    [
        \* To hide variables of the `Cancel` spec from the error trace,
        \* remove the variables below.  The trace will be written in the order
        \* of the fields of this record.
        toR |-> toR
        ,toS |-> toS
        ,rCancel |-> rCancel
        ,reply |-> reply
        ,sCancel |-> sCancel
        ,r |-> r
        ,s |-> s
        ,written |-> written
        
        \* Put additional constant-, state-, and action-level expressions here:
        \* ,_stateNumber |-> _TEPosition
        \* ,_toRUnchanged |-> toR = toR'
        
        \* Format the `toR` variable as Json value.
        \* ,_toRJson |->
        \*     LET J == INSTANCE Json
        \*     IN J!ToJson(toR)
        
        \* Lastly, you may build expressions over arbitrary sets of states by
        \* leveraging the _TETrace operator.  For example, this is how to
        \* count the number of times a spec variable changed up to the current
        \* state in the trace.
        \* ,_toRModCount |->
        \*     LET F[s \in DOMAIN _TETrace] ==
        \*         IF s = 1 THEN 0
        \*         ELSE IF _TETrace[s].toR # _TETrace[s-1].toR
        \*             THEN 1 + F[s-1] ELSE F[s-1]
        \*     IN F[_TEPosition - 1]
    ]

=============================================================================



Parsing and semantic processing can take forever if the trace below is long.
 In this case, it is advised to uncomment the module below to deserialize the
 trace from a generated binary file.

\*
\*---- MODULE Cancel_TETrace ----
\*EXTENDS IOUtils, Cancel, TLC
\*
\*trace == IODeserialize("Cancel_TTrace_1796585212.bin", TRUE)
\*
\*=============================================================================
\*

---- MODULE Cancel_TETrace ----
EXTENDS Cancel, TLC

trace == 
    <<
    ([r |-> "receiving",s |-> "streaming",toR |-> FALSE,sCancel |-> FALSE,toS |-> FALSE,rCancel |-> FALSE,written |-> 0,reply |-> "none"]),
    ([r |-> "receiving",s |-> "streaming",toR |-> FALSE,sCancel |-> FALSE,toS |-> FALSE,rCancel |-> FALSE,written |-> 1,reply |-> "none"]),
    ([r |-> "receiving",s |-> "streaming",toR |-> FALSE,sCancel |-> FALSE,toS |-> FALSE,rCancel |-> FALSE,written |-> 2,reply |-> "none"]),
    ([r |-> "receiving",s |-> "streaming",toR |-> FALSE,sCancel |-> FALSE,toS |-> FALSE,rCancel |-> FALSE,written |-> 3,reply |-> "none"]),
    ([r |-> "receiving",s |-> "streaming",toR |-> TRUE,sCancel |-> TRUE,toS |-> FALSE,rCancel |-> FALSE,written |-> 3,reply |-> "none"]),
    ([r |-> "received",s |-> "streaming",toR |-> TRUE,sCancel |-> TRUE,toS |-> FALSE,rCancel |-> FALSE,written |-> 3,reply |-> "ok"]),
    ([r |-> "received",s |-> "cancelled",toR |-> TRUE,sCancel |-> TRUE,toS |-> FALSE,rCancel |-> FALSE,written |-> 3,reply |-> "ok"])
    >>
----


=============================================================================

---- CONFIG Cancel_TTrace_1796585212 ----
CONSTANTS
    Chunks = 3

INVARIANT
    _inv

CHECK_DEADLOCK
    \* CHECK_DEADLOCK off because of PROPERTY or INVARIANT above.
    FALSE

INIT
    _init

NEXT
    _next

CONSTANT
    _TETrace <- _trace

ALIAS
    _expression
=============================================================================
\* Generated on Sun Dec 06 19:26:56 WET 2026