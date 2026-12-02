// What module.c calls. (A file with //export may only declare in its preamble.)
package main

/*
#cgo CFLAGS: -I${SRCDIR}/..
#include "body.h"
*/
import "C"

import (
	"errors"
	"unsafe"
)

func report(c Context, err error) C.dl_status {
	var failed *Failure
	c.Fail(err.Error())
	if errors.As(err, &failed) {
		return failed.Status
	}
	return C.DL_ERROR
}

//export goBody
func goBody(definition C.uint64_t, host *C.dl_host, raw *C.dl_context, count C.size_t,
	arguments *C.dl_value, result *C.dl_value) C.dl_status {
	c := Context{host, raw}
	var given []Value
	if count > 0 {
		given = unsafe.Slice(arguments, int(count))
	}
	var value Value
	err := guarded(func() (err error) {
		value, err = bodies[definition](c, given)
		return err
	})
	if err != nil {
		return report(c, err)
	}
	*result = value
	return C.DL_OK
}

//export goStart
func goStart(host *C.dl_host, raw *C.dl_context) C.dl_status {
	c := Context{host, raw}
	if err := guarded(func() error { return start(c) }); err != nil {
		return report(c, err)
	}
	return C.DL_OK
}

func main() {} // required for a C library
