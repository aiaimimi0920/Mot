package g2acore

import (
	"errors"
	"reflect"
	"unicode/utf8"
)

// json.Marshal replaces malformed UTF-8 in strings and keys. Reject it before
// marshaling so a digest never silently signs different Unicode text.
func validateUnicodeStrings(value any) error {
	return validateUnicodeValue(reflect.ValueOf(value), 0)
}

func validateUnicodeValue(value reflect.Value, depth int) error {
	if depth > 256 {
		return errors.New("cyclic or excessively nested Go value")
	}
	if !value.IsValid() {
		return nil
	}
	switch value.Kind() {
	case reflect.Pointer, reflect.Interface:
		if !value.IsNil() {
			return validateUnicodeValue(value.Elem(), depth+1)
		}
	case reflect.String:
		if !utf8.ValidString(value.String()) {
			return errors.New("invalid UTF-8 in JSON string")
		}
	case reflect.Slice, reflect.Array:
		for i := 0; i < value.Len(); i++ {
			if err := validateUnicodeValue(value.Index(i), depth+1); err != nil {
				return err
			}
		}
	case reflect.Map:
		iter := value.MapRange()
		for iter.Next() {
			if err := validateUnicodeValue(iter.Key(), depth+1); err != nil {
				return err
			}
			if err := validateUnicodeValue(iter.Value(), depth+1); err != nil {
				return err
			}
		}
	case reflect.Struct:
		for i := 0; i < value.NumField(); i++ {
			field := value.Type().Field(i)
			if field.IsExported() && field.Tag.Get("json") != "-" {
				if err := validateUnicodeValue(value.Field(i), depth+1); err != nil {
					return err
				}
			}
		}
	}
	return nil
}
