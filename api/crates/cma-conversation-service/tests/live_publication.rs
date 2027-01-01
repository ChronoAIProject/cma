use cma_conversation_service::live_publication::{
    loss_handler, publish, recover_lost_publication, PublicationState,
};
use std::{cell::RefCell, rc::Rc};

type Events = Rc<RefCell<Vec<Effect>>>;

#[derive(Debug, Eq, PartialEq)]
enum Effect {
    ReadPublished,
    ReadStaged,
    ReadInput,
    ReadTask,
    TakeActivation,
    Activate(u64),
    Publish(u64),
    Abort(u64),
}

struct Entry {
    receipt: u64,
    input_closed: bool,
    task_finished: bool,
    activation: Option<bool>,
    events: Events,
}

#[derive(Default)]
struct Registry {
    writer_open: Option<bool>,
    staged: Option<Entry>,
    published: Option<Entry>,
    events: Events,
}

impl Registry {
    fn entry(&self, receipt: u64) -> Entry {
        Entry {
            receipt,
            input_closed: false,
            task_finished: false,
            activation: Some(true),
            events: self.events.clone(),
        }
    }
}

impl PublicationState for Registry {
    type Attachment = u64;
    type Entry = Entry;
    type Activation = (bool, Events);
    type ActivationError = ();

    fn published_writer_open(&self, _: &u64) -> Option<bool> {
        self.events.borrow_mut().push(Effect::ReadPublished);
        self.writer_open
    }

    fn take_exact_staged(&mut self, receipt: &u64) -> Option<Entry> {
        self.events.borrow_mut().push(Effect::ReadStaged);
        if self.staged.as_ref()?.receipt != *receipt {
            return None;
        }
        self.staged.take()
    }

    fn input_closed(entry: &Entry) -> bool {
        entry.events.borrow_mut().push(Effect::ReadInput);
        entry.input_closed
    }

    fn task_finished(entry: &Entry) -> bool {
        entry.events.borrow_mut().push(Effect::ReadTask);
        entry.task_finished
    }

    fn take_activation(entry: &mut Entry) -> Option<Self::Activation> {
        entry.events.borrow_mut().push(Effect::TakeActivation);
        entry
            .activation
            .take()
            .map(|result| (result, entry.events.clone()))
    }

    fn activate((ok, events): Self::Activation, receipt: &u64) -> Result<(), ()> {
        events.borrow_mut().push(Effect::Activate(*receipt));
        ok.then_some(()).ok_or(())
    }

    fn insert_published(&mut self, receipt: &u64, entry: Entry) -> Option<Entry> {
        self.events.borrow_mut().push(Effect::Publish(*receipt));
        self.published.replace(entry)
    }

    fn abort(entry: Entry) {
        entry.events.borrow_mut().push(Effect::Abort(entry.receipt));
    }
}

#[test]
fn existing_writer_and_stale_stage_leave_the_staged_entry() {
    use Effect::*;

    for (writer_open, expected) in [(Some(true), true), (Some(false), false)] {
        let mut registry = Registry {
            writer_open,
            ..Registry::default()
        };
        registry.staged = Some(registry.entry(17));

        assert_eq!(publish(&mut registry, &17), expected);
        assert_eq!(*registry.events.borrow(), [ReadPublished]);
        assert_eq!(registry.staged.unwrap().receipt, 17);
    }

    let mut registry = Registry::default();
    registry.staged = Some(registry.entry(29));
    assert!(!publish(&mut registry, &17));
    assert_eq!(*registry.events.borrow(), [ReadPublished, ReadStaged]);
    assert_eq!(registry.staged.unwrap().receipt, 29);
}

#[test]
fn closed_and_finished_stages_abort_before_activation() {
    use Effect::*;

    let mut closed = Registry::default();
    let mut entry = closed.entry(17);
    entry.input_closed = true;
    closed.staged = Some(entry);

    assert!(!publish(&mut closed, &17));
    assert!(closed.staged.is_none());
    assert!(closed.published.is_none());
    assert_eq!(
        *closed.events.borrow(),
        [ReadPublished, ReadStaged, ReadInput, Abort(17)]
    );

    let mut finished = Registry::default();
    let mut entry = finished.entry(17);
    entry.task_finished = true;
    finished.staged = Some(entry);

    assert!(!publish(&mut finished, &17));
    assert!(finished.staged.is_none());
    assert!(finished.published.is_none());
    assert_eq!(
        *finished.events.borrow(),
        [ReadPublished, ReadStaged, ReadInput, ReadTask, Abort(17)]
    );
}

#[test]
fn activation_precedes_publish_and_only_a_replaced_entry_is_aborted() {
    use Effect::*;

    let mut refusing = Registry::default();
    let mut entry = refusing.entry(17);
    entry.activation = Some(false);
    refusing.staged = Some(entry);
    refusing.published = Some(refusing.entry(11));

    assert!(!publish(&mut refusing, &17));
    assert!(refusing.staged.is_none());
    assert_eq!(refusing.published.unwrap().receipt, 11);
    assert_eq!(
        *refusing.events.borrow(),
        [
            ReadPublished,
            ReadStaged,
            ReadInput,
            ReadTask,
            TakeActivation,
            Activate(17),
            Abort(17)
        ]
    );

    let mut accepting = Registry::default();
    accepting.staged = Some(accepting.entry(17));
    accepting.published = Some(accepting.entry(11));

    assert!(publish(&mut accepting, &17));
    assert!(accepting.staged.is_none());
    assert_eq!(accepting.published.unwrap().receipt, 17);
    assert_eq!(
        *accepting.events.borrow(),
        [
            ReadPublished,
            ReadStaged,
            ReadInput,
            ReadTask,
            TakeActivation,
            Activate(17),
            Publish(17),
            Abort(11),
        ]
    );

    let mut no_activation = Registry::default();
    let mut entry = no_activation.entry(17);
    entry.activation = None;
    no_activation.staged = Some(entry);
    assert!(publish(&mut no_activation, &17));
    assert_eq!(
        *no_activation.events.borrow(),
        [
            ReadPublished,
            ReadStaged,
            ReadInput,
            ReadTask,
            TakeActivation,
            Publish(17)
        ]
    );
}

#[test]
fn inspect_handler_only_for_the_exact_lost_publication() {
    let authority = (4, 19);
    let fenced = Some((4, 19, true));
    assert_eq!(
        loss_handler(false, false, authority, fenced, || Some(7)),
        Some(7)
    );
    assert_eq!(
        loss_handler(false, false, authority, fenced, || None::<u64>),
        None
    );
    for (published, staged, watermark) in [
        (true, false, fenced),
        (false, true, fenced),
        (false, false, Some((4, 19, false))),
        (false, false, Some((4, 18, true))),
        (false, false, None),
    ] {
        assert_eq!(
            loss_handler(
                published,
                staged,
                authority,
                watermark,
                || -> Option<u64> { panic!("handler read for a publication that is not lost") }
            ),
            None
        );
    }
}

#[test]
fn recover_only_when_the_next_fence_exists() {
    use std::{
        future::{Future, Ready},
        pin::pin,
        task::{Context, Waker},
    };

    let mut next = None;
    let mut context = Context::from_waker(Waker::noop());
    let recovery = recover_lost_publication(19, |fence| {
        next = Some(fence);
        std::future::ready(())
    });
    assert!(pin!(recovery).poll(&mut context).is_ready());
    assert_eq!(next, Some(20));

    let overflow = recover_lost_publication(u64::MAX, |_| -> Ready<()> {
        panic!("recovery started without a next fence");
    });
    assert!(pin!(overflow).poll(&mut context).is_ready());
}
