// The body interface (../body.h) for Go: a thin face over the host table.
//
// Strings and slices passed to the host are read during the operation only, so Go
// memory can be handed over as it is. Whatever the host returns is copied into Go
// memory, or stays a dl_value, whose object belongs to the runtime.
package main

/*
#cgo CFLAGS: -I${SRCDIR}/..
#include <stdlib.h>
#include "helpers.h"
*/
import "C"

import (
	"errors"
	"fmt"
	"math"
	"unsafe"
)

type Value = C.dl_value

// Failure is why a body or an operation did not succeed.
type Failure struct {
	Status  C.dl_status
	Message string
}

func (f *Failure) Error() string { return f.Message }

func failure(message string) error { return &Failure{C.DL_ERROR, message} }

// Context is an execution context. One goroutine uses it at a time.
type Context struct {
	host *C.dl_host
	raw  *C.dl_context
}

func scalar(kind C.dl_kind, bits uint64) Value {
	var v Value
	v.kind = C.uint32_t(kind)
	*(*uint64)(unsafe.Pointer(&v.as)) = bits
	return v
}

func None() Value           { return scalar(C.DL_NONE, 0) }
func Int(n int64) Value     { return scalar(C.DL_INT, uint64(n)) }
func Float(x float64) Value { return scalar(C.DL_FLOAT, math.Float64bits(x)) }
func Boolean(b bool) Value {
	if b {
		return scalar(C.DL_BOOL, 1)
	}
	return scalar(C.DL_BOOL, 0)
}

func chars(s string) (*C.char, C.size_t) {
	return (*C.char)(unsafe.Pointer(unsafe.StringData(s))), C.size_t(len(s))
}

func first(values []Value) *Value {
	if len(values) == 0 {
		return nil
	}
	return &values[0]
}

func (c Context) check(status C.dl_status) error {
	if status == C.DL_OK {
		return nil
	}
	var out Value
	message := ""
	if C.h_error(c.host, c.raw, &out) == C.DL_OK {
		var view C.dl_text
		if C.h_text(c.host, c.raw, out, &view) == C.DL_OK {
			message = C.GoStringN(view.data, C.int(view.length))
		}
		c.Release(out)
	}
	return &Failure{status, message}
}

func (c Context) made(out *Value, status C.dl_status) (Value, error) {
	if err := c.check(status); err != nil {
		return None(), err
	}
	return *out, nil
}

func (c Context) Fail(message string) {
	s, n := chars(message)
	C.h_fail(c.host, c.raw, s, n)
}

func (c Context) Retain(v Value) {
	if v.kind >= C.DL_TEXT {
		C.h_retain(c.host, c.raw, v)
	}
}

func (c Context) Release(v Value) {
	if v.kind >= C.DL_TEXT {
		C.h_release(c.host, c.raw, v)
	}
}

func (c Context) textOf(kind C.dl_kind, s string) (Value, error) {
	var out Value
	data, n := chars(s)
	status := C.h_make_text(c.host, c.raw, kind, data, n, &out)
	return c.made(&out, status)
}

func (c Context) Text(s string) (Value, error) { return c.textOf(C.DL_TEXT, s) }
func (c Context) Code(s string) (Value, error) { return c.textOf(C.DL_CODE, s) }

func (c Context) Bytes(b []byte) (Value, error) {
	var out Value
	status := C.h_make_bytes(c.host, c.raw, (*C.uint8_t)(unsafe.SliceData(b)), C.size_t(len(b)), &out)
	return c.made(&out, status)
}

func (c Context) Line(line, file string) (Value, error) {
	var out Value
	s, n := chars(line)
	f, fn := chars(file)
	status := C.h_make_line(c.host, c.raw, s, n, f, fn, &out)
	return c.made(&out, status)
}

func (c Context) List(items []Value) (Value, error) {
	var out Value
	status := C.h_make_list(c.host, c.raw, first(items), C.size_t(len(items)), &out)
	return c.made(&out, status)
}

func (c Context) Table(keys []string, values []Value) (Value, error) {
	if len(keys) != len(values) {
		return None(), errors.New("a table needs a value for each key")
	}
	// an array of texts holds pointers, so it and the keys must be C memory
	texts := (*C.dl_text)(C.malloc(C.size_t(len(keys)+1) * C.size_t(unsafe.Sizeof(C.dl_text{}))))
	defer C.free(unsafe.Pointer(texts))
	for i, key := range keys {
		copied := C.CString(key)
		defer C.free(unsafe.Pointer(copied))
		unsafe.Slice(texts, len(keys))[i] = C.h_text_of(copied, C.size_t(len(key)))
	}
	var out Value
	status := C.h_make_table(c.host, c.raw, texts, first(values), C.size_t(len(values)), &out)
	return c.made(&out, status)
}

func (c Context) String(v Value) (string, error) {
	var view C.dl_text
	if err := c.check(C.h_text(c.host, c.raw, v, &view)); err != nil {
		return "", err
	}
	return C.GoStringN(view.data, C.int(view.length)), nil
}

func (c Context) Integer(v Value) (int64, error) {
	if v.kind != C.DL_INT {
		return 0, failure("expected an integer")
	}
	return *(*int64)(unsafe.Pointer(&v.as)), nil
}

func (c Context) Length(v Value) (int, error) {
	var n C.size_t
	err := c.check(C.h_length(c.host, c.raw, v, &n))
	return int(n), err
}

func (c Context) Item(list Value, i int) (Value, error) {
	var out Value
	status := C.h_item(c.host, c.raw, list, C.size_t(i), &out)
	return c.made(&out, status)
}

func (c Context) Ints(list Value) ([]int64, error) {
	n, err := c.Length(list)
	if err != nil {
		return nil, err
	}
	into := make([]int64, n)
	err = c.check(C.h_ints(c.host, c.raw, list, (*C.int64_t)(unsafe.SliceData(into)), C.size_t(n)))
	return into, err
}

func (c Context) Fork() (Context, error) {
	var raw *C.dl_context
	err := c.check(C.h_fork(c.host, c.raw, &raw))
	return Context{c.host, raw}, err
}

func (c Context) Detach() (Context, error) {
	var raw *C.dl_context
	err := c.check(C.h_detach(c.host, c.raw, &raw))
	return Context{c.host, raw}, err
}

// Close ends a forked or detached context.
func (c Context) Close()          { C.h_close(c.host, c.raw) }
func (c Context) Cancelled() bool { return bool(C.h_cancelled(c.host, c.raw)) }

func (c Context) Resolve(from uint64, pattern string) (C.dl_phrase, error) {
	var phrase C.dl_phrase
	s, n := chars(pattern)
	err := c.check(C.h_resolve(c.host, c.raw, C.uint64_t(from), s, n, &phrase))
	return phrase, err
}

func (c Context) Call(phrase C.dl_phrase, arguments []Value) (Value, error) {
	var out Value
	status := C.h_call(c.host, c.raw, phrase, C.size_t(len(arguments)), first(arguments), &out)
	return c.made(&out, status)
}

func (c Context) Run(line string) (Value, error) {
	var out Value
	s, n := chars(line)
	status := C.h_run(c.host, c.raw, s, n, &out)
	return c.made(&out, status)
}

func (c Context) Answer() (Value, error) {
	var out Value
	status := C.h_answer(c.host, c.raw, &out)
	return c.made(&out, status)
}

func (c Context) SetAnswer(v Value) error { return c.check(C.h_set_answer(c.host, c.raw, v)) }

func (c Context) Variable(name string) (Value, error) {
	var out Value
	s, n := chars(name)
	status := C.h_variable(c.host, c.raw, s, n, &out)
	return c.made(&out, status)
}

func (c Context) SetVariable(name string, v Value) error {
	s, n := chars(name)
	return c.check(C.h_set_variable(c.host, c.raw, s, n, v))
}

func (c Context) Say(v Value) error { return c.check(C.h_say(c.host, c.raw, v)) }

func (c Context) Info(what C.dl_info) (Value, error) {
	var out Value
	status := C.h_info(c.host, c.raw, what, &out)
	return c.made(&out, status)
}

// guarded runs work with its panics kept inside: a panic nothing recovers, in any
// goroutine, would end the whole program.
func guarded(work func() error) (err error) {
	defer func() {
		if p := recover(); p != nil {
			err = failure(fmt.Sprintf("panicked: %v", p))
		}
	}()
	return work()
}
