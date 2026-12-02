// The conformance bodies in Go, the same as ../rust/bodies.rs (../harness.c calls them).
package main

/*
#cgo CFLAGS: -I${SRCDIR}/..
#include "body.h"
*/
import "C"

import (
	"fmt"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

type Body func(Context, []Value) (Value, error)

const phrasesID = 13 // the ids are the positions in bodies, as in harness.c

var bodies []Body

var plus atomic.Uint64

var kept struct {
	sync.Mutex
	value *Value
}

func init() {
	bodies = []Body{
		echo, build, keep, dropKept, fail, panics, threadPanics, sayThreads, forks, leakFork,
		detached, detachedFails, cancel, phrases, empty, sumItems, sumInts, state, runText, badValues,
	}
}

func start(c Context) error {
	phrase, err := c.Resolve(phrasesID, "A0 + A1")
	plus.Store(uint64(phrase))
	return err
}

func argument(a []Value, i int) (Value, error) {
	if i >= len(a) {
		return None(), failure("missing argument")
	}
	return a[i], nil
}

func integer(c Context, a []Value, i int) (int64, error) {
	v, err := argument(a, i)
	if err != nil {
		return 0, err
	}
	return c.Integer(v)
}

func echo(c Context, a []Value) (Value, error) {
	v, err := argument(a, 0)
	if err == nil {
		c.Retain(v) // an argument is borrowed; a result is given away
	}
	return v, err
}

func build(c Context, _ []Value) (Value, error) {
	var failed error
	var held []Value
	defer func() {
		for _, v := range held {
			c.Release(v)
		}
	}()
	hold := func(v Value, err error) Value {
		if err != nil {
			failed = err
		} else {
			held = append(held, v)
		}
		return v
	}
	text := hold(c.Text("héllo"))
	bytes := hold(c.Bytes([]byte("a\x00b")))
	code := hold(c.Code("a + 1"))
	line := hold(c.Line("say 1", "main.def"))
	first := []Value{None(), Boolean(true), Int(-1 << 63)}
	inner := hold(c.List(first))
	table := hold(c.Table([]string{"key"}, []Value{text}))
	if failed != nil {
		return None(), failed
	}
	return c.List([]Value{first[0], first[1], first[2], Float(2.5), text, bytes, code, line, inner, table})
}

func keep(c Context, a []Value) (Value, error) {
	v, err := argument(a, 0)
	if err != nil {
		return None(), err
	}
	c.Retain(v)
	kept.Lock()
	defer kept.Unlock()
	kept.value = &v
	return None(), nil
}

func dropKept(_ Context, _ []Value) (Value, error) {
	kept.Lock()
	defer kept.Unlock()
	if kept.value == nil {
		return None(), failure("nothing is kept")
	}
	v := *kept.value
	kept.value = nil
	return v, nil // the reference passes to the runtime
}

func fail(c Context, _ []Value) (Value, error) {
	held, err := c.Text("released though the body fails")
	if err != nil {
		return None(), err
	}
	defer c.Release(held)
	return None(), failure("this body fails")
}

func panics(c Context, _ []Value) (Value, error) {
	held, err := c.Text("released though the body panics")
	if err != nil {
		return None(), err
	}
	defer c.Release(held)
	var nothing *int
	*nothing = 1 // a fault the Go runtime turns into a panic, through a signal
	return None(), nil
}

// together runs work in a goroutine per forked context, and gives the first error.
func together(c Context, count int, work func(n int, child Context) error) error {
	children := make([]Context, count)
	for n := range children {
		child, err := c.Fork()
		if err != nil {
			for _, made := range children[:n] {
				made.Close()
			}
			return err
		}
		children[n] = child
	}
	errs := make(chan error, count)
	for n, child := range children {
		go func() {
			defer child.Close()
			errs <- guarded(func() error { return work(n, child) })
		}()
	}
	var first error
	for range children {
		if err := <-errs; err != nil && first == nil {
			first = err
		}
	}
	return first
}

func threadPanics(c Context, _ []Value) (Value, error) {
	err := together(c, 1, func(int, Context) error { panic("on purpose, in a goroutine") })
	if err != nil {
		return None(), failure("a thread panicked: " + err.Error())
	}
	return None(), nil
}

func say(c Context, line string) error {
	v, err := c.Text(line)
	if err != nil {
		return err
	}
	defer c.Release(v)
	return c.Say(v)
}

func sayThreads(c Context, a []Value) (Value, error) {
	threads, err := integer(c, a, 0)
	if err != nil {
		return None(), err
	}
	times, err := integer(c, a, 1)
	if err != nil {
		return None(), err
	}
	return None(), together(c, int(threads), func(n int, child Context) error {
		for i := range times {
			if err := say(child, fmt.Sprintf("thread %d line %d", n, i)); err != nil {
				return err
			}
			runtime.Gosched() // so that goroutines move between threads while they use a context
		}
		return nil
	})
}

func integerVariable(c Context, name string) (int64, error) {
	v, err := c.Variable(name)
	if err != nil {
		return 0, err
	}
	return c.Integer(v)
}

func forks(c Context, a []Value) (Value, error) {
	count, err := integer(c, a, 0)
	if err != nil {
		return None(), err
	}
	return None(), together(c, int(count), func(n int, child Context) error {
		if x, err := integerVariable(child, "x"); err != nil || x != 1 {
			return failure("a fork starts with a copy")
		}
		if err := child.SetVariable("x", Int(int64(100+n))); err != nil {
			return err
		}
		if err := child.SetVariable("own", Int(int64(n))); err != nil {
			return err
		}
		mine := strings.Repeat(string(rune('a'+n)), 200)
		for range 500 {
			v, err := child.Text(mine)
			if err != nil {
				return err
			}
			err = child.SetVariable("shared_name", v)
			child.Release(v)
			if err != nil {
				return err
			}
			read, err := child.Variable("shared_name")
			if err != nil {
				return err
			}
			seen, err := child.String(read)
			child.Release(read)
			if err != nil || len(seen) != 200 || strings.Count(seen, seen[:1]) != 200 {
				return failure("a shared value was torn")
			}
		}
		if x, err := integerVariable(child, "x"); err != nil || x != int64(100+n) {
			return failure("a fork keeps its own")
		}
		return nil
	})
}

func leakFork(c Context, _ []Value) (Value, error) {
	_, err := c.Fork()
	return None(), err
}

func detached(c Context, _ []Value) (Value, error) {
	if err := c.SetVariable("x", Int(7)); err != nil {
		return None(), err
	}
	own, err := c.Detach()
	if err != nil {
		return None(), err
	}
	err = c.SetVariable("x", Int(8)) // after detaching: the copy keeps 7
	go func() {
		defer own.Close()
		err := guarded(func() error {
			time.Sleep(30 * time.Millisecond)
			x, err := integerVariable(own, "x")
			if err != nil {
				return err
			}
			return say(own, fmt.Sprintf("later, with x %d", x))
		})
		if err != nil {
			own.Fail(err.Error())
		}
	}()
	return None(), err
}

func detachedFails(c Context, _ []Value) (Value, error) {
	own, err := c.Detach()
	if err != nil {
		return None(), err
	}
	go func() {
		defer own.Close()
		own.Fail("detached work failed")
	}()
	return None(), nil
}

func cancel(c Context, _ []Value) (Value, error) {
	for !c.Cancelled() {
		time.Sleep(time.Millisecond)
	}
	return None(), &Failure{C.DL_CANCELLED, "cancelled"}
}

func phrases(c Context, a []Value) (Value, error) {
	if len(a) != 2 {
		return None(), failure("missing argument")
	}
	return c.Call(C.dl_phrase(plus.Load()), a)
}

func empty(Context, []Value) (Value, error) { return None(), nil }

func sumItems(c Context, a []Value) (Value, error) {
	list, err := argument(a, 0)
	if err != nil {
		return None(), err
	}
	n, err := c.Length(list)
	if err != nil {
		return None(), err
	}
	total := int64(0)
	for i := range n {
		item, err := c.Item(list, i)
		if err != nil {
			return None(), err
		}
		x, err := c.Integer(item)
		c.Release(item)
		if err != nil {
			return None(), err
		}
		total += x
	}
	return Int(total), nil
}

func sumInts(c Context, a []Value) (Value, error) {
	list, err := argument(a, 0)
	if err != nil {
		return None(), err
	}
	numbers, err := c.Ints(list)
	total := int64(0)
	for _, x := range numbers {
		total += x
	}
	return Int(total), err
}

func information(c Context, what C.dl_info) (string, error) {
	v, err := c.Info(what)
	if err != nil {
		return "", err
	}
	defer c.Release(v)
	return c.String(v)
}

func state(c Context, _ []Value) (Value, error) {
	if err := c.SetAnswer(Int(42)); err != nil {
		return None(), err
	}
	answer, err := c.Answer()
	if err != nil {
		return None(), err
	}
	if err := c.SetVariable("seen", answer); err != nil {
		return None(), err
	}
	file, err := information(c, C.DL_FILE)
	if err != nil {
		return None(), err
	}
	language, err := information(c, C.DL_LANGUAGE)
	if err != nil {
		return None(), err
	}
	seen, err := integerVariable(c, "seen")
	if err != nil {
		return None(), err
	}
	return c.Text(fmt.Sprintf("%s %s %d", file, language, seen))
}

func runText(c Context, _ []Value) (Value, error) { return c.Run("say 1") }

func badValues(c Context, _ []Value) (Value, error) {
	zero := 0.0
	return None(), c.SetAnswer(Float(zero / zero))
}
