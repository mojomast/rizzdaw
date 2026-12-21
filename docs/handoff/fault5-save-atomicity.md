Independent priority-5 probe (save failure/cancellation/recovery fault injection), scratch at `5d7321b1`:

- save_copy into read-only project directory fails with named context "creating copy staging directory" — no partial copy, no silent success.
- Source project file byte-preserved through the fault (416 bytes intact).
- After restoring permissions, save_copy succeeds and the recovered copy is **byte-identical** to the pre-fault baseline — zero content drift through the fault-recovery cycle.
