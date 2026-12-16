---- MODULE Relay ----
EXTENDS Naturals

CONSTANTS Chunks, PowerLosses

VARIABLES s, relay, disk, unsynced, acked, have, r, confirming, cause, losses

vars == <<s, relay, disk, unsynced, acked, have, r, confirming, cause, losses>>

SFinal == {"delivered", "cancelled", "notCollected"}

TypeOK ==
  /\ s \in {"depositing", "kept"} \cup SFinal
  /\ relay \in {"open", "delivered", "deleted"}
  /\ disk \in 0..Chunks /\ unsynced \in 0..Chunks /\ disk + unsynced <= Chunks
  /\ acked \in 0..Chunks
  /\ have \in 0..Chunks
  /\ r \in {"waiting", "collecting", "received", "gone"}
  /\ confirming \in BOOLEAN
  /\ cause \in {"none", "cancelled", "deadline"}
  /\ losses \in 0..PowerLosses

Init ==
  /\ s = "depositing" /\ relay = "open"
  /\ disk = 0 /\ unsynced = 0 /\ acked = 0
  /\ have = 0 /\ r = "waiting" /\ confirming = FALSE /\ cause = "none" /\ losses = 0

SenderSendsChunk ==
  /\ s = "depositing" /\ relay = "open" /\ disk + unsynced < Chunks
  /\ unsynced' = unsynced + 1
  /\ UNCHANGED <<s, relay, disk, acked, have, r, confirming, cause, losses>>

RelaySyncs ==
  /\ unsynced > 0
  /\ disk' = disk + unsynced /\ unsynced' = 0
  /\ UNCHANGED <<s, relay, acked, have, r, confirming, cause, losses>>

RelayAnswers ==
  /\ s = "depositing" /\ relay = "open" /\ acked < disk
  /\ acked' = disk
  /\ UNCHANGED <<s, relay, disk, unsynced, have, r, confirming, cause, losses>>

RelayLosesPower ==
  /\ unsynced > 0 /\ losses < PowerLosses
  /\ unsynced' = 0 /\ losses' = losses + 1
  /\ UNCHANGED <<s, relay, disk, acked, have, r, confirming, cause>>

SenderHearsKept ==
  /\ s = "depositing" /\ acked = Chunks
  /\ s' = "kept"
  /\ UNCHANGED <<relay, disk, unsynced, acked, have, r, confirming, cause, losses>>

ReceiverCollectsChunk ==
  /\ r \in {"waiting", "collecting"} /\ relay = "open" /\ have < disk
  /\ have' = have + 1 /\ r' = "collecting"
  /\ UNCHANGED <<s, relay, disk, unsynced, acked, confirming, cause, losses>>

ReceiverPublishes ==
  /\ r = "collecting" /\ have = Chunks
  /\ r' = "received" /\ confirming' = TRUE
  /\ UNCHANGED <<s, relay, disk, unsynced, acked, have, cause, losses>>

ConfirmationArrives ==
  /\ confirming /\ confirming' = FALSE
  /\ relay' = IF relay = "open" THEN "delivered" ELSE relay
  /\ UNCHANGED <<s, disk, unsynced, acked, have, r, cause, losses>>

ConfirmationLost ==
  /\ confirming /\ confirming' = FALSE
  /\ UNCHANGED <<s, relay, disk, unsynced, acked, have, r, cause, losses>>

ReceiverSeesItAgainAndConfirms ==
  /\ r = "received" /\ relay = "open" /\ ~confirming
  /\ confirming' = TRUE
  /\ UNCHANGED <<s, relay, disk, unsynced, acked, have, r, cause, losses>>

SenderCancels ==
  /\ s \in {"depositing", "kept"} /\ relay = "open"
  /\ s' = "cancelled" /\ relay' = "deleted" /\ cause' = "cancelled"
  /\ UNCHANGED <<disk, unsynced, acked, have, r, confirming, losses>>

DeadlinePasses ==
  /\ relay = "open"
  /\ relay' = "deleted" /\ cause' = "deadline"
  /\ UNCHANGED <<s, disk, unsynced, acked, have, r, confirming, losses>>

SenderHearsOutcome ==
  /\ s \in {"depositing", "kept"}
  /\ relay /= "open"
  /\ s' = IF relay = "delivered" THEN "delivered" ELSE "notCollected"
  /\ UNCHANGED <<relay, disk, unsynced, acked, have, r, confirming, cause, losses>>

CollectionCut ==
  /\ r = "collecting" /\ relay = "deleted" /\ have < Chunks
  /\ r' = "gone"
  /\ UNCHANGED <<s, relay, disk, unsynced, acked, have, confirming, cause, losses>>

Done ==
  /\ s \in SFinal /\ r \in {"waiting", "received", "gone"} /\ relay /= "open" /\ ~confirming
  /\ UNCHANGED vars

Next ==
  \/ SenderSendsChunk \/ RelaySyncs \/ RelayAnswers \/ RelayLosesPower \/ SenderHearsKept
  \/ ReceiverCollectsChunk \/ ReceiverPublishes \/ ConfirmationArrives \/ ConfirmationLost
  \/ ReceiverSeesItAgainAndConfirms \/ SenderCancels \/ DeadlinePasses
  \/ SenderHearsOutcome \/ CollectionCut \/ Done

Progress ==
  /\ WF_vars(SenderSendsChunk) /\ WF_vars(RelaySyncs) /\ WF_vars(RelayAnswers)
  /\ WF_vars(SenderHearsKept) /\ WF_vars(ReceiverCollectsChunk) /\ WF_vars(ReceiverPublishes)
  /\ SF_vars(ConfirmationArrives) /\ WF_vars(ReceiverSeesItAgainAndConfirms)
  /\ WF_vars(SenderHearsOutcome) /\ WF_vars(CollectionCut)

Spec == Init /\ [][Next]_vars /\ Progress

KeptMeansOnDisk == s = "kept" => (disk = Chunks \/ relay /= "open")
ReceivedMeansWhole == r = "received" => have = Chunks
DeliveredMeansReceived == relay = "delivered" => r = "received"
SenderDeliveredMeansReceived == s = "delivered" => r = "received"
DeletedOnlyWithCause == relay = "deleted" => cause /= "none"
CollectsOnlyWhatIsOnDisk == have <= disk

KeptEndsDeliveredOrWithCause ==
  [](s = "kept" => <>(s = "delivered" \/ cause /= "none"))
SenderAlwaysLearns == <>(s \in SFinal)
====
