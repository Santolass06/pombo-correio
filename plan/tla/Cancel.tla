---- MODULE Cancel ----
EXTENDS Naturals

CONSTANT Chunks

VARIABLES s, r, written, sCancel, rCancel, toR, toS, reply

vars == <<s, r, written, sCancel, rCancel, toR, toS, reply>>

SFinal == {"sent", "cancelled", "failed"}
RFinal == {"received", "cancelled", "failed"}

TypeOK ==
  /\ s \in {"streaming"} \cup SFinal
  /\ r \in {"receiving"} \cup RFinal
  /\ written \in 0..Chunks
  /\ sCancel \in BOOLEAN /\ rCancel \in BOOLEAN
  /\ toR \in BOOLEAN /\ toS \in BOOLEAN
  /\ reply \in {"none", "ok", "conflict"}

Init ==
  /\ s = "streaming" /\ r = "receiving" /\ written = 0
  /\ sCancel = FALSE /\ rCancel = FALSE
  /\ toR = FALSE /\ toS = FALSE /\ reply = "none"

Chunk ==
  /\ s = "streaming" /\ ~sCancel /\ r = "receiving" /\ ~rCancel
  /\ written < Chunks
  /\ written' = written + 1
  /\ UNCHANGED <<s, r, sCancel, rCancel, toR, toS, reply>>

Publish ==
  /\ r = "receiving" /\ ~rCancel /\ written = Chunks
  /\ r' = "received" /\ reply' = "ok"
  /\ UNCHANGED <<s, written, sCancel, rCancel, toR, toS>>

PersonCancelsSending ==
  /\ s = "streaming" /\ ~sCancel
  /\ sCancel' = TRUE /\ toR' = TRUE
  /\ UNCHANGED <<s, r, written, rCancel, toS, reply>>

PersonCancelsReception ==
  /\ r = "receiving" /\ ~rCancel
  /\ rCancel' = TRUE /\ toS' = TRUE
  /\ UNCHANGED <<s, r, written, sCancel, toR, reply>>

NoticeReachesReceiver ==
  /\ toR /\ toR' = FALSE
  /\ rCancel' = (rCancel \/ r = "receiving")
  /\ UNCHANGED <<s, r, written, sCancel, toS, reply>>

NoticeReachesSender ==
  /\ toS /\ toS' = FALSE
  /\ sCancel' = (sCancel \/ s = "streaming")
  /\ UNCHANGED <<s, r, written, rCancel, toR, reply>>

NoticeLost ==
  /\ (toR \/ toS)
  /\ toR' = FALSE /\ toS' = FALSE
  /\ UNCHANGED <<s, r, written, sCancel, rCancel, reply>>

ReceiverStops ==
  /\ r = "receiving" /\ rCancel
  /\ r' = "cancelled" /\ reply' = "conflict"
  /\ UNCHANGED <<s, written, sCancel, rCancel, toR, toS>>

StreamCutUnderReceiver ==
  /\ r = "receiving" /\ s = "cancelled" /\ written < Chunks
  /\ r' = IF rCancel THEN "cancelled" ELSE "failed"
  /\ UNCHANGED <<s, written, sCancel, rCancel, toR, toS, reply>>

SenderEnds ==
  /\ s = "streaming"
  /\ (sCancel \/ reply /= "none")
  /\ s' = IF sCancel THEN "cancelled"
          ELSE IF reply = "ok" THEN "sent"
          ELSE "cancelled"
  /\ UNCHANGED <<r, written, sCancel, rCancel, toR, toS, reply>>

Done ==
  /\ s \in SFinal /\ r \in RFinal
  /\ UNCHANGED vars

Next ==
  \/ Chunk \/ Publish \/ PersonCancelsSending \/ PersonCancelsReception
  \/ NoticeReachesReceiver \/ NoticeReachesSender \/ NoticeLost
  \/ ReceiverStops \/ StreamCutUnderReceiver \/ SenderEnds \/ Done

Fairness ==
  /\ WF_vars(Chunk) /\ WF_vars(Publish) /\ WF_vars(ReceiverStops)
  /\ WF_vars(StreamCutUnderReceiver) /\ WF_vars(SenderEnds)
  /\ WF_vars(NoticeReachesReceiver \/ NoticeReachesSender \/ NoticeLost)

Spec == Init /\ [][Next]_vars /\ Fairness

SentMeansReceived == s = "sent" => r = "received"
ReceivedMeansWhole == r = "received" => written = Chunks
BothSidesEnd == <>(s \in SFinal /\ r \in RFinal)
FinalStaysFinal ==
  /\ [][(s \in SFinal) => s' = s]_vars
  /\ [][(r \in RFinal) => r' = r]_vars

SidesAgree == ~(s = "cancelled" /\ r = "received")
====
