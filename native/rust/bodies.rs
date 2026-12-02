//! The conformance bodies, written against the interface (../harness.c calls them).
mod dl;

use dl::{Context, Failure, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

type Answer = Result<Value, Failure>;

static PLUS: AtomicU64 = AtomicU64::new(0);
static KEPT: Mutex<Option<(u32, u32, u64)>> = Mutex::new(None);

fn argument(arguments: &[Value], i: usize) -> Result<Value, Failure> {
    arguments.get(i).copied().ok_or_else(|| "missing argument".into())
}

fn echo(c: &Context, a: &[Value]) -> Answer {
    let v = argument(a, 0)?;
    c.retain(v); // an argument is borrowed; a result is given away
    Ok(v)
}

fn build(c: &Context, _: &[Value]) -> Answer {
    let text = c.text_value("héllo")?;
    let bytes = c.bytes_value(b"a\0b")?;
    let code = c.code_value("a + 1")?;
    let line = c.line_value("say 1", "main.def")?;
    let first = [Value::NONE, Value::boolean(true), Value::int(i64::MIN)];
    let inner = c.list_value(&first)?;
    let table = c.table_value(&["key"], &[text.value])?;
    let all = c.list_value(&[first[0], first[1], first[2], Value::float(2.5), text.value, bytes.value,
                             code.value, line.value, inner.value, table.value])?;
    Ok(all.take())
}

fn keep(c: &Context, a: &[Value]) -> Answer {
    let v = argument(a, 0)?;
    c.retain(v);
    *KEPT.lock().unwrap() = Some((v.kind, v.reserved, v.bits));
    Ok(Value::NONE)
}

fn drop_kept(_: &Context, _: &[Value]) -> Answer {
    let (kind, reserved, bits) = KEPT.lock().unwrap().take().ok_or("nothing is kept")?;
    Ok(Value { kind, reserved, bits }) // the reference passes to the runtime
}

fn fail(c: &Context, _: &[Value]) -> Answer {
    let _held = c.text_value("released though the body fails")?;
    Err("this body fails".into())
}

fn panics(c: &Context, _: &[Value]) -> Answer {
    let _held = c.text_value("released though the body panics")?;
    panic!("on purpose");
}

fn thread_panics(c: &Context, _: &[Value]) -> Answer {
    let child = c.fork()?;
    let joined = std::thread::spawn(move || { let _child = child; panic!("on purpose, in a thread") }).join();
    match joined {
        Ok(()) => Ok(Value::NONE),
        Err(_) => Err("a thread panicked".into()),
    }
}

fn say_threads(c: &Context, a: &[Value]) -> Answer {
    let (threads, times) = (c.int(argument(a, 0)?)?, c.int(argument(a, 1)?)?);
    let children: Vec<Context> = (0..threads).map(|_| c.fork()).collect::<Result<_, _>>()?;
    std::thread::scope(|scope| {
        let handles: Vec<_> = children.into_iter().enumerate().map(|(n, child)| scope.spawn(move || {
            for i in 0..times {
                child.say(child.text_value(&format!("thread {n} line {i}"))?.value)?;
            }
            Ok::<(), Failure>(())
        })).collect();
        handles.into_iter().try_for_each(|h| h.join().map_err(|_| Failure::from("a thread panicked"))?)
    })?;
    Ok(Value::NONE)
}

fn forks(c: &Context, a: &[Value]) -> Answer {
    let threads = c.int(argument(a, 0)?)?;
    let children: Vec<Context> = (0..threads).map(|_| c.fork()).collect::<Result<_, _>>()?;
    std::thread::scope(|scope| {
        let handles: Vec<_> = children.into_iter().enumerate().map(|(n, child)| scope.spawn(move || {
            if child.int(child.variable("x")?.value)? != 1 { return Err("a fork starts with a copy".into()); }
            child.set_variable("x", Value::int(100 + n as i64))?;
            child.set_variable("own", Value::int(n as i64))?;
            let mine = char::from(b'a' + n as u8).to_string().repeat(200);
            for _ in 0..500 {
                child.set_variable("shared_name", child.text_value(&mine)?.value)?;
                let seen = child.string(child.variable("shared_name")?.value)?;
                if seen.len() != 200 || !seen.bytes().all(|b| Some(b) == seen.bytes().next()) {
                    return Err("a shared value was torn".into());
                }
            }
            if child.int(child.variable("x")?.value)? != 100 + n as i64 { return Err("a fork keeps its own".into()); }
            Ok::<(), Failure>(())
        })).collect();
        handles.into_iter().try_for_each(|h| h.join().map_err(|_| Failure::from("a thread panicked"))?)
    })?;
    Ok(Value::NONE)
}

fn leak_fork(c: &Context, _: &[Value]) -> Answer {
    std::mem::forget(c.fork()?);
    Ok(Value::NONE)
}

fn detached(c: &Context, _: &[Value]) -> Answer {
    c.set_variable("x", Value::int(7))?;
    let own = c.detach()?;
    c.set_variable("x", Value::int(8))?; // after detaching: the copy keeps 7
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        let result = (|| {
            let x = own.int(own.variable("x")?.value)?;
            own.say(own.text_value(&format!("later, with x {x}"))?.value)
        })();
        if let Err(failure) = result { own.fail(&failure.message) }
    });
    Ok(Value::NONE)
}

fn detached_fails(c: &Context, _: &[Value]) -> Answer {
    let own = c.detach()?;
    std::thread::spawn(move || own.fail("detached work failed"));
    Ok(Value::NONE)
}

fn cancel(c: &Context, _: &[Value]) -> Answer {
    while !c.cancelled() { std::thread::sleep(Duration::from_millis(1)) }
    Err(Failure { status: dl::CANCELLED, message: "cancelled".into() })
}

fn phrases(c: &Context, a: &[Value]) -> Answer {
    Ok(c.call(PLUS.load(Ordering::Acquire), &[argument(a, 0)?, argument(a, 1)?])?.take())
}

fn empty(_: &Context, _: &[Value]) -> Answer { Ok(Value::NONE) }

fn sum_items(c: &Context, a: &[Value]) -> Answer {
    let list = argument(a, 0)?;
    let mut total = 0;
    for i in 0..c.length(list)? { total += c.int(c.item(list, i)?.value)?; }
    Ok(Value::int(total))
}

fn sum_ints(c: &Context, a: &[Value]) -> Answer {
    Ok(Value::int(c.ints(argument(a, 0)?)?.iter().sum()))
}

fn state(c: &Context, _: &[Value]) -> Answer {
    c.set_answer(Value::int(42))?;
    c.set_variable("seen", c.answer()?.value)?;
    let file = c.string(c.info(0)?.value)?;
    let language = c.string(c.info(2)?.value)?;
    let seen = c.int(c.variable("seen")?.value)?;
    Ok(c.text_value(&format!("{file} {language} {seen}"))?.take())
}

fn run_text(c: &Context, _: &[Value]) -> Answer { Ok(c.run("say 1")?.take()) }

fn bad_values(c: &Context, _: &[Value]) -> Answer {
    c.set_answer(Value::float(f64::NAN))?;
    Ok(Value::NONE)
}

unsafe extern "C" fn start(host: &'static dl::Host, raw: dl::Raw) -> i32 {
    let context = Context::borrowed(host, raw);
    if host.version != dl::VERSION { context.fail("another host version"); return dl::ERROR; }
    match context.resolve(PHRASES, "A0 + A1") {
        Ok(phrase) => { PLUS.store(phrase, Ordering::Release); dl::OK }
        Err(failure) => { context.fail(&failure.message); failure.status }
    }
}

const PHRASES: u64 = 13; // the ids are the positions below, as in harness.c

#[cfg(not(other_version))]
const BUILT_FOR: u32 = dl::VERSION;
#[cfg(other_version)]
const BUILT_FOR: u32 = dl::VERSION + 1;

#[no_mangle]
pub extern "C" fn dl_module_rust() -> *const dl::Module {
    static MODULE: std::sync::OnceLock<dl::Module> = std::sync::OnceLock::new();
    MODULE.get_or_init(|| {
        let bodies = [
            body!(echo), body!(build), body!(keep), body!(drop_kept), body!(fail), body!(panics),
            body!(thread_panics), body!(say_threads), body!(forks), body!(leak_fork), body!(detached),
            body!(detached_fails), body!(cancel), body!(phrases), body!(empty), body!(sum_items),
            body!(sum_ints), body!(state), body!(run_text), body!(bad_values),
        ];
        let entries: Vec<dl::BodyEntry> = bodies.into_iter().enumerate()
            .map(|(definition, body)| dl::BodyEntry { definition: definition as u64, body }).collect();
        let entries = Box::leak(entries.into_boxed_slice());
        dl::Module {
            version: BUILT_FOR,
            size: std::mem::size_of::<dl::Module>() as u32,
            language: dl::Text::of("rust"),
            count: entries.len(),
            bodies: entries.as_ptr(),
            start: Some(start),
            stop: None,
        }
    })
}
